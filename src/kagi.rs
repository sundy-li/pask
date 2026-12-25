//! Client for Kagi Quick Answer (https://kagi.com/), with follow-ups in Kagi Assistant.
//!
//! Captured from the logged-in web page:
//! - First turn = Quick Answer:
//!   1. `GET https://kagi.com/socket/search?q=...` (SSE). The `search_results_json` event
//!      carries `{items, answer_box}`. This uses one search from the account quota.
//!   2. `POST https://assistant-api.kagi.com/mother/context` with `{query, items, answer_box}`.
//!      The stream is `update:{...}\0\n` records and one `final:{...}`; the final record
//!      has `output_data.markdown` and a `thread_id`.
//! - Follow-ups continue that thread the way the page's "follow up" box does, in Assistant:
//!   1. `GET  assistant.kagi.com/api/v2/conversations/{thread}/init` gives `active_branch.uuid`.
//!   2. `POST assistant.kagi.com/api/v2/branches/{branch}/respond` gives `assistant_turn_uuid`.
//!   3. `GET  assistant.kagi.com/api/v2/turns/{turn}/stream` (SSE) streams `node.*` events.
//! - Auth is the `kagi_session` cookie of a logged-in browser.

use anyhow::{Context, Result, anyhow, bail};
use futures_util::StreamExt;
use serde_json::{Value, json};

use crate::Answer;

const SEARCH_URL: &str = "https://kagi.com/socket/search";
const CONTEXT_URL: &str = "https://assistant-api.kagi.com/mother/context";
const ASSISTANT_API: &str = "https://assistant.kagi.com/api/v2";
/// The model the page's Quick Answer follow-ups use.
const MODEL: &str = "ki_quick";

pub struct Kagi {
    http: reqwest::Client,
    cookie: String,
    thread: Option<Thread>,
}

struct Thread {
    id: String,
    branch: Option<String>,
}

impl Kagi {
    pub fn new(session: &str) -> Result<Self> {
        let http = reqwest::Client::builder().user_agent(crate::USER_AGENT).build()?;
        Ok(Self { http, cookie: format!("kagi_session={}", session.trim()), thread: None })
    }

    /// Continues a thread saved by [`Kagi::state`] in an earlier run. The next
    /// question goes to Kagi Assistant, like a follow-up in the same run.
    pub fn resume(session: &str, state: &Value) -> Result<Self> {
        let mut k = Self::new(session)?;
        let id = state["thread_id"].as_str().filter(|v| !v.is_empty());
        let Some(id) = id else { bail!("Kagi resume state needs thread_id") };
        let branch = state["branch"].as_str().filter(|v| !v.is_empty()).map(str::to_string);
        k.thread = Some(Thread { id: id.to_string(), branch });
        Ok(k)
    }

    /// What [`Kagi::resume`] needs to continue this thread in another run;
    /// `null` before the first answer gives a thread.
    pub fn state(&self) -> Value {
        match &self.thread {
            Some(t) => json!({"thread_id": t.id, "branch": t.branch}),
            None => Value::Null,
        }
    }

    /// Forget the conversation; the next question is a fresh Quick Answer.
    pub fn reset(&mut self) {
        self.thread = None;
    }

    /// Asks `query` in the current thread (a new Quick Answer if there is none).
    /// Text goes to `on_delta` as it arrives; the whole answer is returned at the end.
    pub async fn ask(&mut self, query: &str, on_delta: &mut dyn FnMut(&str)) -> Result<Answer> {
        match self.thread.take() {
            None => self.quick_answer(query, on_delta).await,
            Some(mut t) => {
                let answer = self.follow_up(&mut t, query, on_delta).await;
                self.thread = Some(t);
                answer
            }
        }
    }

    async fn quick_answer(&mut self, query: &str, on_delta: &mut dyn FnMut(&str)) -> Result<Answer> {
        let results = self.search(query).await?;
        let body = json!({
            "query": query,
            "items": results.get("items").cloned().unwrap_or(json!([])),
            "answer_box": results.get("answer_box").cloned().unwrap_or(Value::Null),
        });
        let resp = self
            .http
            .post(CONTEXT_URL)
            .header("cookie", &self.cookie)
            .header("accept", "application/vnd.kagi.stream")
            .header("origin", "https://kagi.com")
            .header("referer", "https://kagi.com/")
            .json(&body)
            .send()
            .await
            .context("POST mother/context")?;
        let mut stream = check(resp).await?.bytes_stream();
        let mut ctx = ContextStream::default();
        let mut buf = Vec::new();
        let mut fin = None;
        'read: while let Some(chunk) = stream.next().await {
            buf.extend_from_slice(&chunk?);
            while let Some(pos) = buf.iter().position(|&b| b == 0) {
                let rec: Vec<u8> = buf.drain(..=pos).collect();
                fin = ctx.record(&String::from_utf8_lossy(&rec[..pos]), on_delta)?;
                if fin.is_some() {
                    break 'read;
                }
            }
        }
        if fin.is_none() {
            fin = ctx.record(&String::from_utf8_lossy(&buf), on_delta)?;
        }
        let fin = fin.ok_or_else(|| anyhow!("Quick Answer stream ended without a final answer"))?;
        if let Some(id) = fin["thread_id"].as_str().filter(|id| !id.is_empty() && !id.starts_with("00000000")) {
            self.thread = Some(Thread { id: id.to_string(), branch: None });
        }
        Ok(answer_from_final(&fin))
    }

    /// Runs a search and returns the `search_results_json` payload.
    async fn search(&self, query: &str) -> Result<Value> {
        let resp = self
            .http
            .get(SEARCH_URL)
            .query(&[("q", query)])
            .header("cookie", &self.cookie)
            .header("accept", "text/event-stream")
            .send()
            .await
            .context("GET socket/search")?;
        search_results(&check(resp).await?.text().await?)
    }

    async fn follow_up(&self, t: &mut Thread, query: &str, on_delta: &mut dyn FnMut(&str)) -> Result<Answer> {
        let branch = match &t.branch {
            Some(b) => b.clone(),
            None => {
                let url = format!("{ASSISTANT_API}/conversations/{}/init", t.id);
                let resp = self.http.get(url).header("cookie", &self.cookie).send().await?;
                let init: Value = check(resp).await?.json().await?;
                init["active_branch"]["uuid"]
                    .as_str()
                    .ok_or_else(|| anyhow!("conversation has no active branch"))?
                    .to_string()
            }
        };
        let resp = self
            .http
            .post(format!("{ASSISTANT_API}/branches/{branch}/respond"))
            .header("cookie", &self.cookie)
            .header("origin", "https://assistant.kagi.com")
            .json(&json!({
                "content": query,
                "model": MODEL,
                "enable_search": true,
                "lens_id": null,
                "personalization": true,
                "operation": "new_turn",
            }))
            .send()
            .await
            .context("POST respond")?;
        let r: Value = check(resp).await?.json().await?;
        let turn = r["assistant_turn_uuid"].as_str().ok_or_else(|| anyhow!("no assistant turn in {r}"))?;
        t.branch = Some(r["branch_uuid"].as_str().unwrap_or(&branch).to_string());

        let resp = self
            .http
            .get(format!("{ASSISTANT_API}/turns/{turn}/stream"))
            .header("cookie", &self.cookie)
            .header("accept", "text/event-stream")
            .send()
            .await
            .context("GET turn stream")?;
        let mut stream = check(resp).await?.bytes_stream();
        let mut turn = TurnState::default();
        let mut buf = Vec::new();
        while let Some(chunk) = stream.next().await {
            buf.extend_from_slice(&chunk?);
            while let Some(pos) = buf.iter().position(|&b| b == b'\n') {
                let line: Vec<u8> = buf.drain(..=pos).collect();
                if turn.feed(String::from_utf8_lossy(&line).trim(), on_delta)? {
                    return turn.finish();
                }
            }
        }
        turn.feed(String::from_utf8_lossy(&buf).trim(), on_delta)?;
        turn.finish()
    }
}

/// Returns the `search_results_json` payload of a `socket/search` stream.
fn search_results(text: &str) -> Result<Value> {
    let mut remaining = None;
    for data in text.lines().filter_map(|l| l.strip_prefix("data:")) {
        let Ok(Value::Array(events)) = serde_json::from_str::<Value>(data.trim()) else {
            continue;
        };
        for e in events {
            if e["tag"] == "search_results_json"
                && let Some(payload) = e["payload"].as_str()
            {
                return serde_json::from_str(payload).context("parse search_results_json");
            }
            if e["tag"] == "free_search_remaining" {
                remaining = e["payload"].as_i64().or_else(|| e["payload"].as_str()?.trim().parse().ok());
            }
        }
    }
    match remaining {
        Some(n) if n <= 0 => bail!(
            "the Kagi trial has no searches left (free_search_remaining = {n}); trial searches do not reset, \
             see https://kagi.com/settings/consumption"
        ),
        Some(n) => bail!("Kagi returned no search results ({n} trial searches left)"),
        None => bail!("Kagi returned no search results; the session may be logged out or out of searches"),
    }
}

/// Turns HTTP errors into messages that say what to do.
async fn check(resp: reqwest::Response) -> Result<reqwest::Response> {
    let status = resp.status();
    if status.is_success() {
        return Ok(resp);
    }
    let body = resp.text().await.unwrap_or_default();
    if status.as_u16() == 401 || body.contains("not_authenticated") {
        bail!("kagi_session is not logged in or expired; update it (see README)");
    }
    bail!("HTTP {status}: {}", body.chars().take(300).collect::<String>())
}

/// Reads the `\0`-separated records of a `mother/context` stream.
#[derive(Default)]
struct ContextStream {
    /// Preview text already sent to `on_delta`.
    shown: String,
}

impl ContextStream {
    /// Handles one record. Returns the `final` record's JSON once it arrives.
    ///
    /// Each `update` carries the whole answer so far as HTML. Its text, rendered by
    /// [`html_preview`], usually extends the previous one; the new tail goes to `on_delta`.
    /// An update that rewrites earlier text sends nothing.
    fn record(&mut self, rec: &str, on_delta: &mut dyn FnMut(&str)) -> Result<Option<Value>> {
        let rec = rec.trim();
        if let Some(data) = rec.strip_prefix("update:") {
            if let Ok(v) = serde_json::from_str::<Value>(data)
                && let Some(html) = v["output_text"].as_str()
            {
                let text = html_preview(html);
                if let Some(tail) = text.strip_prefix(self.shown.as_str())
                    && !tail.is_empty()
                {
                    on_delta(tail);
                    self.shown = text;
                }
            }
        } else if let Some(data) = rec.strip_prefix("final:") {
            let v: Value = serde_json::from_str(data).context("parse final record")?;
            if !v["error"].is_null() && v["error"] != false {
                bail!("{}", strip_tags(v["output_text"].as_str().unwrap_or("Quick Answer failed")));
            }
            return Ok(Some(v));
        } else if let Some(html) = rec.strip_prefix("limit_notice.html:") {
            bail!("Kagi limit reached: {}", strip_tags(html));
        }
        Ok(None)
    }
}

/// Renders a Quick Answer `update` HTML as markdown-like text for streaming.
/// Citation marks (`<sup>`) are left out: their numbers differ from the final answer's.
fn html_preview(html: &str) -> String {
    let mut out = String::new();
    let mut sup = 0usize;
    let mut rest = html;
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix('<') {
            let Some(end) = after.find('>') else { break };
            let tag = after[..end].trim_end_matches('/').trim();
            rest = &after[end + 1..];
            let (close, name) = match tag.strip_prefix('/') {
                Some(n) => (true, n),
                None => (false, tag),
            };
            let name = name.split_whitespace().next().unwrap_or_default().to_ascii_lowercase();
            if name == "sup" {
                sup = if close { sup.saturating_sub(1) } else { sup + 1 };
                continue;
            }
            if sup > 0 {
                continue;
            }
            match (name.as_str(), close) {
                ("strong" | "b", _) => out.push_str("**"),
                ("em" | "i", _) => out.push('*'),
                ("code", _) => out.push('`'),
                ("li", false) => out.push_str("- "),
                ("li" | "ul" | "ol" | "br", _) => newlines(&mut out, 1),
                ("p", true) => newlines(&mut out, 2),
                (h, false) if h.len() == 2 && h.starts_with('h') && h.as_bytes()[1].is_ascii_digit() => {
                    out.push_str(&"#".repeat(usize::from(h.as_bytes()[1] - b'0')));
                    out.push(' ');
                }
                (h, true) if h.len() == 2 && h.starts_with('h') && h.as_bytes()[1].is_ascii_digit() => {
                    newlines(&mut out, 2);
                }
                _ => {}
            }
            continue;
        }
        let end = rest.find('<').unwrap_or(rest.len());
        if sup == 0 {
            for c in decode_entities(&rest[..end]).chars() {
                let line_start = out.is_empty() || out.ends_with('\n');
                match c {
                    // Newlines in the HTML source are layout, not text.
                    '\n' | '\r' => {}
                    ' ' if line_start || out.ends_with(' ') => {}
                    c => out.push(c),
                }
            }
        }
        rest = &rest[end..];
    }
    while out.contains("\n\n\n") {
        out = out.replace("\n\n\n", "\n\n");
    }
    out.trim_end().to_string()
}

/// Ends the line, dropping trailing spaces.
fn newlines(out: &mut String, n: usize) {
    out.truncate(out.trim_end_matches(' ').len());
    out.push_str(&"\n".repeat(n));
}

fn decode_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&#x27;", "'")
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
}

fn answer_from_final(fin: &Value) -> Answer {
    let data = &fin["output_data"];
    let mut text = data["markdown"].as_str().unwrap_or_default().trim().to_string();
    if text.is_empty() {
        text = strip_tags(fin["output_text"].as_str().unwrap_or_default());
    }
    Answer {
        text,
        related: strings(&data["followup_questions"]),
        sources: data["md_references"].as_str().map(|s| s.trim().replace("  \n", "\n")).filter(|s| !s.is_empty()),
    }
}

/// Collects the text of an Assistant turn from its SSE events.
#[derive(Default)]
struct TurnState {
    text_nodes: Vec<String>,
    text: String,
}

impl TurnState {
    /// Handles one SSE line. Returns true when the turn is over.
    fn feed(&mut self, line: &str, on_delta: &mut dyn FnMut(&str)) -> Result<bool> {
        let Some(data) = line.strip_prefix("data:") else {
            return Ok(false);
        };
        let Ok(v) = serde_json::from_str::<Value>(data.trim()) else {
            return Ok(false);
        };
        if v["is_final"] == true {
            return Ok(true);
        }
        let e = &v["event"];
        let p = &e["payload"];
        let node = e["node_id"].as_str().unwrap_or_default();
        match e["type"].as_str().unwrap_or_default() {
            "node.created" if p["kind"] == "text" => {
                self.text_nodes.push(node.to_string());
                self.push(p["content"].as_str().unwrap_or_default(), on_delta);
            }
            "node.delta" if self.text_nodes.iter().any(|n| n == node) => {
                self.push(p["delta"].as_str().unwrap_or_default(), on_delta);
            }
            "turn.completed" => return Ok(true),
            t if t.contains("failed") || t.contains("error") => {
                bail!("Kagi Assistant {t}: {p}");
            }
            _ => {}
        }
        Ok(false)
    }

    fn push(&mut self, text: &str, on_delta: &mut dyn FnMut(&str)) {
        if !text.is_empty() {
            self.text.push_str(text);
            on_delta(text);
        }
    }

    fn finish(self) -> Result<Answer> {
        if self.text.trim().is_empty() {
            bail!("empty answer");
        }
        Ok(Answer { text: self.text.trim().to_string(), ..Default::default() })
    }
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array().map(|a| a.iter().filter_map(|s| s.as_str().map(String::from)).collect()).unwrap_or_default()
}

fn strip_tags(html: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resume_round_trips_thread() {
        assert_eq!(Kagi::new("x").unwrap().state(), serde_json::Value::Null);
        let k = Kagi::resume("x", &serde_json::json!({"thread_id": "t-1", "branch": "b-1"})).unwrap();
        assert_eq!(k.state(), serde_json::json!({"thread_id": "t-1", "branch": "b-1"}));
        let k = Kagi::resume("x", &serde_json::json!({"thread_id": "t-1", "branch": null})).unwrap();
        assert_eq!(k.state(), serde_json::json!({"thread_id": "t-1", "branch": null}));
        assert!(Kagi::resume("x", &serde_json::json!({})).is_err());
    }

    /// `update` records captured from a real `mother/context` stream (links shortened).
    const UPDATES: [&str; 4] = [
        r#"update:{"output_text":"<p><strong>1+1 = 2。</strong> 这是</p>","output_data":null,"tokens":0,"type":"Update"}"#,
        r#"update:{"output_text":"<p><strong>1+1 = 2。</strong> 这是标准十进制算术中加法的基本结果 <sup><a href=\"https://a\">1</a></sup> <sup><a href=\"https://a\">2</a></sup>。</p>\n<p>在不同进制下结果</p>","output_data":null,"tokens":0,"type":"Update"}"#,
        r#"update:{"output_text":"<p><strong>1+1 = 2。</strong> 这是标准十进制算术中加法的基本结果 <sup><a href=\"https://a\">1</a></sup> <sup><a href=\"https://a\">2</a></sup>。</p>\n<p>在不同进制下结果不同：</p>\n<ul>\n<li>**十进制（及 n ≥ 3 的进制</li>\n</ul>","output_data":null,"tokens":0,"type":"Update"}"#,
        r#"update:{"output_text":"<p><strong>1+1 = 2。</strong> 这是标准十进制算术中加法的基本结果 <sup><a href=\"https://a\">1</a></sup> <sup><a href=\"https://a\">2</a></sup>。</p>\n<p>在不同进制下结果不同：</p>\n<ul>\n<li><strong>十进制（及 n ≥ 3 的进制）：</strong> 1+1 = 2 <sup><a href=\"https://a\">3</a></sup></li>\n<li><strong>二进制：</strong> 1+1 = 10 <sup><a href=\"https://a\">4</a></sup></li>\n</ul>","output_data":null,"tokens":0,"type":"Update"}"#,
    ];

    #[test]
    fn streams_quick_answer_updates() {
        let mut ctx = ContextStream::default();
        let mut deltas: Vec<String> = vec![];
        let mut on = |t: &str| deltas.push(t.to_string());
        for u in UPDATES {
            assert!(ctx.record(u, &mut on).unwrap().is_none());
        }
        // An update that rewrites earlier text sends nothing.
        let rewrite = r#"update:{"output_text":"<p>2</p>","output_data":null}"#;
        assert!(ctx.record(rewrite, &mut on).unwrap().is_none());
        let fin = r#"final:{"output_text":"<p>2</p>","output_data":{"markdown":"**2** 【1】","md_references":"[1] [a](https://a)  \n[2] [b](https://b)","followup_questions":["q1"]},"type":"Final","thread_id":"t-1"}"#;
        let fin = ctx.record(&format!("\n{fin}"), &mut on).unwrap().unwrap();
        assert_eq!(
            deltas.concat(),
            "**1+1 = 2。** 这是标准十进制算术中加法的基本结果 。\n\n在不同进制下结果不同：\n\n\
             - **十进制（及 n ≥ 3 的进制）：** 1+1 = 2\n- **二进制：** 1+1 = 10"
        );
        assert_eq!(deltas.len(), 4);
        assert_eq!(fin["thread_id"], "t-1");
        let a = answer_from_final(&fin);
        assert_eq!(a.text, "**2** 【1】");
        assert_eq!(a.related, vec!["q1"]);
        assert_eq!(a.sources.as_deref(), Some("[1] [a](https://a)\n[2] [b](https://b)"));
    }

    #[test]
    fn search_reports_used_up_trial() {
        let ok = r#"data: [{"tag":"free_search_remaining","payload":7},{"tag":"search_results_json","payload":"{\"items\":[]}"}]"#;
        assert_eq!(search_results(ok).unwrap()["items"], serde_json::json!([]));
        let out = r#"data: [{"tag":"free_search_remaining","payload":0}]"#;
        assert!(search_results(out).unwrap_err().to_string().contains("no searches left"));
        assert!(search_results("data: []").unwrap_err().to_string().contains("logged out"));
    }

    #[test]
    fn quick_answer_limit_is_an_error() {
        let mut on = |_: &str| {};
        let r = ContextStream::default().record("limit_notice.html:<p>Out of searches</p>", &mut on);
        assert!(r.unwrap_err().to_string().contains("Out of searches"));
    }

    #[test]
    fn collects_only_text_nodes() {
        let mut t = TurnState::default();
        let mut deltas: Vec<String> = vec![];
        let mut on = |d: &str| deltas.push(d.to_string());
        let lines = [
            r#"data: {"event": {"type": "node.created", "node_id": "th", "payload": {"kind": "activity", "content": "The"}}}"#,
            r#"data: {"event": {"type": "node.delta", "node_id": "th", "payload": {"delta": " user asks"}}}"#,
            r#"data: {"event": {"type": "node.created", "node_id": "tx", "payload": {"kind": "text", "format": "markdown"}}}"#,
            r#"data: {"event": {"type": "node.delta", "node_id": "tx", "payload": {"delta": "6"}}}"#,
            r#"data: {"event": {"type": "node.delta", "node_id": "tx", "payload": {"delta": "7"}}}"#,
        ];
        for l in lines {
            assert!(!t.feed(l, &mut on).unwrap());
        }
        assert!(t.feed(r#"data: {"event": {"type": "turn.completed", "payload": {}}}"#, &mut on).unwrap());
        assert_eq!(deltas, ["6", "7"]);
        assert_eq!(t.finish().unwrap().text, "67");
    }
}
