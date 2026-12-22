//! Client for 秘塔 AI 搜索 (https://metaso.cn/), logged out.
//!
//! Captured from the web page:
//! - `GET https://metaso.cn/` carries the API token in `<meta id="meta-token" content="...">`.
//! - The page identifies a visitor by a `tid` cookie: a random UUID it creates on the first
//!   visit and keeps for two years. Without it, the chat API answers `429 Too Many Requests`.
//!   Logged-out visitors get a small number of answers; then the stream sends an error
//!   (`4001 搜索次数超出限制`, or `429`). A logged-in browser's cookie lifts that.
//! - `POST https://metaso.cn/api/search/chat` streams the answer as SSE, OpenAI-style
//!   `choices[0].delta` chunks. A follow-up sends the conversation id from `conversation_init`
//!   and the previous `response_message_init` id as its parent.

use anyhow::{Context, Result, anyhow, bail};
use futures_util::StreamExt;
use serde_json::{Value, json};

use crate::{Answer, USER_AGENT};

const HOME_URL: &str = "https://metaso.cn/";
const CHAT_URL: &str = "https://metaso.cn/api/search/chat";
const MODEL: &str = "fast_thinking";

pub struct Metaso {
    http: reqwest::Client,
    cookie: String,
    token: String,
    conv: Option<Conversation>,
}

#[derive(Clone)]
struct Conversation {
    id: String,
    /// The last answer's message id; the next question replies to it.
    parent: String,
}

impl Metaso {
    /// Loads the API token. `cookie` is sent with every request and must hold a `tid`.
    pub async fn connect(cookie: String, state: Option<&Value>) -> Result<Self> {
        let http = reqwest::Client::builder().user_agent(USER_AGENT).build()?;
        let html = http
            .get(HOME_URL)
            .header("cookie", &cookie)
            .send()
            .await
            .context("GET metaso.cn")?
            .error_for_status()?
            .text()
            .await?;
        let token = meta_token(&html).ok_or_else(|| anyhow!("metaso.cn did not send a meta-token"))?;
        let conv = match state {
            Some(s) => {
                let field = |k: &str| s[k].as_str().filter(|v| !v.is_empty()).map(str::to_string);
                let (Some(id), Some(parent)) = (field("conversation_id"), field("parent_id")) else {
                    bail!("秘塔 resume state needs conversation_id and parent_id");
                };
                Some(Conversation { id, parent })
            }
            None => None,
        };
        Ok(Self { http, cookie, token, conv })
    }

    /// What [`Metaso::connect`] needs to continue this conversation in another run;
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

    /// Asks `query` in the current conversation. Text goes to `on_delta` as it arrives;
    /// the whole answer is returned at the end.
    pub async fn ask(&mut self, query: &str, on_delta: &mut dyn FnMut(&str)) -> Result<Answer> {
        let resp = self
            .http
            .post(CHAT_URL)
            .header("cookie", &self.cookie)
            .header("token", &self.token)
            .header("metaso-pc", "pc")
            .header("accept", "text/event-stream")
            .header("origin", "https://metaso.cn")
            .header("referer", HOME_URL)
            .json(&request_body(query, self.conv.as_ref(), &self.token))
            .send()
            .await
            .context("POST api/search/chat")?
            .error_for_status()?;
        let mut stream = resp.bytes_stream();
        let mut turn = Turn::new(self.conv.clone());
        let mut buf = Vec::new();
        while let Some(chunk) = stream.next().await {
            buf.extend_from_slice(&chunk?);
            while let Some(pos) = buf.iter().position(|&b| b == b'\n') {
                let line: Vec<u8> = buf.drain(..=pos).collect();
                turn.feed(String::from_utf8_lossy(&line).trim(), on_delta)?;
            }
        }
        turn.feed(String::from_utf8_lossy(&buf).trim(), on_delta)?;
        let (answer, conv) = turn.finish()?;
        self.conv = conv;
        Ok(answer)
    }
}

/// A `tid` the way the page makes one: a random UUID, lowercase.
pub fn new_tid() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// The cookie header to send: the configured one, with `tid` added when it has none.
pub fn cookie_with_tid(configured: Option<&str>, tid: &str) -> String {
    let configured = configured.map(str::trim).unwrap_or_default();
    let has_tid = configured.split(';').any(|kv| kv.trim().starts_with("tid="));
    match (configured.is_empty(), has_tid) {
        (true, _) => format!("tid={tid}"),
        (false, true) => configured.to_string(),
        (false, false) => format!("{configured}; tid={tid}"),
    }
}

fn meta_token(html: &str) -> Option<String> {
    let at = html.find(r#"id="meta-token""#)?;
    let rest = &html[at..html[at..].find('>').map_or(html.len(), |e| at + e)];
    let start = rest.find(r#"content=""#)? + r#"content=""#.len();
    let end = rest[start..].find('"')?;
    Some(rest[start..start + end].to_string()).filter(|t| !t.is_empty())
}

/// The JSON body the page sends, for a first question or a follow-up.
fn request_body(query: &str, conv: Option<&Conversation>, token: &str) -> Value {
    let temp = || format!("temp-{}", uuid::Uuid::new_v4());
    let mut message = json!({
        "id": temp(),
        "key": temp(),
        "conversationId": conv.map_or_else(temp, |c| c.id.clone()),
        "role": "user",
        "content": query,
        "markdownContent": query,
        "engineType": "",
        "filter": "all",
        "contentType": 0,
        "outputHtml": false,
        "mode": "detail",
        "model": MODEL,
        "outputStyle": "正常",
    });
    let mut body = json!({
        "model": MODEL,
        "stream": true,
        "messages": [],
        "engineType": "",
        "mode": "detail",
        "filter": "all",
        "outputHtml": false,
        "outputStyle": "正常",
        "darkMode": false,
        "outputLanguage": "中文",
        "htmlNoDisplayEnable": true,
        "metaso-pc": "pc",
        "token": token,
    });
    if let Some(c) = conv {
        message["parentId"] = json!(c.parent);
        body["displayContent"] = json!(query);
        body["conversationId"] = json!(c.id);
        body["parentMessageId"] = json!(c.parent);
    }
    body["messages"] = json!([message]);
    body
}

/// Collects one answer from the SSE lines of `api/search/chat`.
struct Turn {
    text: String,
    citations: Vec<Value>,
    conv_id: Option<String>,
    response_id: Option<String>,
}

impl Turn {
    fn new(conv: Option<Conversation>) -> Self {
        Self { text: String::new(), citations: vec![], conv_id: conv.map(|c| c.id), response_id: None }
    }

    fn feed(&mut self, line: &str, on_delta: &mut dyn FnMut(&str)) -> Result<()> {
        let Some(data) = line.strip_prefix("data:").map(str::trim) else {
            return Ok(());
        };
        let Ok(v) = serde_json::from_str::<Value>(data) else {
            return Ok(());
        };
        let id = || v["data"]["id"].as_str().map(str::to_string);
        match v["type"].as_str() {
            Some("conversation_init") => self.conv_id = id(),
            Some("response_message_init") => self.response_id = id(),
            Some("error") => {
                let code = v["code"].as_i64().unwrap_or_default();
                let msg = v["msg"].as_str().unwrap_or("unknown error");
                if code == 429 || code == 4001 {
                    bail!(
                        "秘塔 visitor limit reached ({code} {msg}); log in on metaso.cn and put the \
                         browser's Cookie header in [metaso] cookie of the config file"
                    );
                }
                bail!("秘塔 error {code}: {msg}");
            }
            _ => {}
        }
        // `reasoning_content` is the search progress and thinking; only `content` is the answer.
        let delta = &v["choices"][0]["delta"];
        if let Some(t) = delta["content"].as_str()
            && !t.is_empty()
        {
            self.text.push_str(t);
            on_delta(t);
        }
        if let Some(c) = delta["citations"].as_array() {
            self.citations.extend(c.iter().filter(|c| c["link"].is_string()).cloned());
        }
        Ok(())
    }

    fn finish(self) -> Result<(Answer, Option<Conversation>)> {
        let text = self.text.trim().to_string();
        if text.is_empty() {
            bail!("empty answer");
        }
        let sources = self
            .citations
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let title = c["title"].as_str().filter(|t| !t.is_empty()).unwrap_or("link");
                format!("[{}] [{title}]({})", i + 1, c["link"].as_str().unwrap_or_default())
            })
            .collect::<Vec<_>>()
            .join("\n");
        let conv = match (self.conv_id, self.response_id) {
            (Some(id), Some(parent)) => Some(Conversation { id, parent }),
            _ => None,
        };
        let answer = Answer { text, related: vec![], sources: Some(sources).filter(|s| !s.is_empty()) };
        Ok((answer, conv))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lines captured from a real first-turn stream (long fields shortened).
    const FIRST: [&str; 8] = [
        r#"data:{"data":{"id":"2135216139232788481"},"type":"conversation_init"}"#,
        r#"data:{"data":{"id":"2135216139257954304"},"type":"user_message_init"}"#,
        r#"data:{"data":{"id":"2135216139232788480"},"type":"response_message_init"}"#,
        r#"data:{"type":"heartbeat"}"#,
        r#"data:{"created":1797910172,"model":"metaso-qa-with-agent","id":"01a29bcc","choices":[{"delta":{"took":0.55,"role":"assistant","reasoning_content":"\n☑ 完成"},"index":0}],"object":"chat.completion.qa_with_agent"}"#,
        r#"data:{"created":1797910172,"model":"metaso-qa-with-agent","id":"01a29bcc","choices":[{"delta":{"role":"assistant","content":"Rust 1.85 于 **2025年2月20日**发布[[1]]。"},"index":0}],"object":"chat.completion.qa_with_agent"}"#,
        r#"data:{"created":1797910172,"model":"metaso-qa-with-agent","id":"01a29bcc","choices":[{"delta":{"role":"assistant","citations":[{"title":"Rust 1.85","link":"https://www.21cto.com/article/8184664282400227","snippet":"…"}]},"index":0}],"object":"chat.completion.qa_with_agent"}"#,
        "data:[DONE]",
    ];

    #[test]
    fn parses_a_first_turn() {
        let mut t = Turn::new(None);
        let mut deltas = vec![];
        for l in FIRST {
            t.feed(l, &mut |d| deltas.push(d.to_string())).unwrap();
        }
        let (a, conv) = t.finish().unwrap();
        assert_eq!(deltas, ["Rust 1.85 于 **2025年2月20日**发布[[1]]。"]);
        assert_eq!(a.text, deltas[0]);
        assert_eq!(a.sources.as_deref(), Some("[1] [Rust 1.85](https://www.21cto.com/article/8184664282400227)"));
        let conv = conv.unwrap();
        assert_eq!((conv.id.as_str(), conv.parent.as_str()), ("2135216139232788481", "2135216139232788480"));
    }

    #[test]
    fn follow_up_keeps_the_conversation_and_moves_the_parent() {
        let prev = Conversation { id: "c1".into(), parent: "r1".into() };
        let body = request_body("q2", Some(&prev), "tok");
        assert_eq!(body["messages"][0]["conversationId"], "c1");
        assert_eq!(body["messages"][0]["parentId"], "r1");
        assert_eq!(body["parentMessageId"], "r1");
        assert_eq!(body["token"], "tok");
        let first = request_body("q1", None, "tok");
        assert!(first["messages"][0]["conversationId"].as_str().unwrap().starts_with("temp-"));
        assert!(first.get("parentMessageId").is_none());

        // A follow-up stream has no conversation_init.
        let mut t = Turn::new(Some(prev));
        let lines = [
            r#"data:{"data":{"id":"2135216243999027200"},"type":"response_message_init"}"#,
            r#"data:{"choices":[{"delta":{"role":"assistant","content":"小明 😊"},"index":0}]}"#,
        ];
        for l in lines {
            t.feed(l, &mut |_| {}).unwrap();
        }
        let (a, conv) = t.finish().unwrap();
        assert_eq!(a.text, "小明 😊");
        let conv = conv.unwrap();
        assert_eq!((conv.id.as_str(), conv.parent.as_str()), ("c1", "2135216243999027200"));
    }

    #[test]
    fn rate_limit_is_an_error() {
        let mut t = Turn::new(None);
        let l = r#"data:{"msg":"Too Many Requests","code":429,"showToast":false,"type":"error"}"#;
        assert!(t.feed(l, &mut |_| {}).unwrap_err().to_string().contains("visitor limit"));
        let l = r#"data:{"msg":"搜索次数超出限制","code":4001,"type":"error"}"#;
        assert!(Turn::new(None).feed(l, &mut |_| {}).unwrap_err().to_string().contains("[metaso] cookie"));
    }

    #[test]
    fn finds_the_token_and_builds_the_cookie() {
        let html = r#"<meta name="referrer" content="no-referrer"><meta id="meta-token" content="wr8+pH==">"#;
        assert_eq!(meta_token(html).as_deref(), Some("wr8+pH=="));
        assert_eq!(meta_token("<html></html>"), None);
        assert_eq!(cookie_with_tid(None, "t1"), "tid=t1");
        assert_eq!(cookie_with_tid(Some("a=1"), "t1"), "a=1; tid=t1");
        assert_eq!(cookie_with_tid(Some("tid=mine; a=1"), "t1"), "tid=mine; a=1");
    }
}
