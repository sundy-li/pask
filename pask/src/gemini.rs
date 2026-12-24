//! Client for Gemini (https://gemini.google.com/), as a guest or logged in through
//! `pask login gemini`.
//!
//! Captured from the web app (the same API [Gemini-API] uses):
//! - `GET /app` has the page values `cfb2h` (build label), `FdrFJe` (session id) and, when
//!   logged in, `SNlM0e` (the `at` token). A guest first gets google.com's cookies.
//! - `POST /_/BardChatUi/data/assistant.lamda.BardFrontendService/StreamGenerate` takes a
//!   form with `at` and `f.req = [null, "<inner JSON array>"]`. The reply is `)]}'`, then
//!   lines of byte counts and JSON arrays of `["wrb.fr", null, "<JSON>"]` parts; each part
//!   repeats the whole answer so far.
//! - A follow-up sends the conversation's metadata `[cid, rid, rcid, …, context]` back.
//! - Slot 45 of the inner request set to 1 makes it a temporary chat, kept out of the
//!   history (the page's "temporary chat").
//!
//! [Gemini-API]: https://github.com/HanaokaYuzu/Gemini-API

use std::sync::Arc;

use anyhow::{Context, Result, bail};
use futures_util::StreamExt;
use rand::Rng;
use reqwest::Url;
use reqwest::cookie::{CookieStore, Jar};
use serde_json::{Value, json};

use crate::config::{self, Session};
use crate::{Answer, Channel, USER_AGENT};

const APP_URL: &str = "https://gemini.google.com/app";
const GENERATE_URL: &str =
    "https://gemini.google.com/_/BardChatUi/data/assistant.lamda.BardFrontendService/StreamGenerate";
const ROTATE_URL: &str = "https://accounts.google.com/RotateCookies";
const LANGUAGE: &str = "zh-CN";

pub struct Gemini {
    http: reqwest::Client,
    jar: Arc<Jar>,
    /// The `pask login gemini` session, if any.
    login: Option<Session>,
    /// `SNlM0e`; empty for a guest.
    at: String,
    build: String,
    sid: String,
    reqid: u64,
    /// Ask in temporary chats (`[gemini] temporary`).
    temporary: bool,
    /// `[cid, rid, rcid, …, context]` of the conversation; the default starts a new one.
    meta: Vec<Value>,
}

fn new_meta() -> Vec<Value> {
    let mut m = vec![Value::Null; 10];
    for i in [0, 1, 2, 9] {
        m[i] = json!("");
    }
    m
}

impl Gemini {
    /// Connects as the `pask login gemini` user, or as a guest without one. `temporary`
    /// asks in temporary chats. `state` is a saved [`Gemini::state`].
    pub async fn connect(login: Option<Session>, temporary: bool, state: Option<&Value>) -> Result<Self> {
        let jar = Arc::new(Jar::default());
        // The app page sends a 20 KB Content-Security-Policy header, more than hyper's
        // default HTTP/2 header limit (16 KB).
        let http = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .cookie_provider(jar.clone())
            .http2_max_header_list_size(256 * 1024)
            .build()?;
        let meta = match state.and_then(|s| s["metadata"].as_array()) {
            Some(m) if m.len() == 10 => m.clone(),
            Some(_) => bail!("Gemini resume state needs a metadata array of 10"),
            None => new_meta(),
        };
        let reqid = rand::thread_rng().gen_range(10000..99999);
        let mut g = Self { http, jar, login, at: String::new(), build: String::new(), sid: String::new(), reqid, temporary, meta };
        g.init().await.context("connect Gemini")?;
        Ok(g)
    }

    async fn init(&mut self) -> Result<()> {
        let google: Url = "https://google.com".parse()?;
        let Some(login) = &self.login else {
            // google.com hands a guest the cookies the app expects.
            self.http.get("https://www.google.com/").send().await?;
            return self.load_page().await;
        };
        for kv in login.cookie.split(';').map(str::trim).filter(|kv| kv.contains('=')) {
            self.jar.add_cookie_str(&format!("{kv}; Domain=.google.com; Path=/; Secure"), &google);
        }
        self.load_page().await?;
        if self.at.is_empty() {
            // `__Secure-1PSIDTS` expires often; Google hands out a new one here.
            let r = self
                .http
                .post(ROTATE_URL)
                .header("content-type", "application/json")
                .header("origin", "https://accounts.google.com")
                .body(r#"[000,"-0000000000000000000"]"#)
                .send()
                .await?;
            if r.status().is_success() {
                self.load_page().await?;
            }
            if self.at.is_empty() {
                bail!("the Gemini login expired; {}", crate::login::hint(Channel::Gemini));
            }
            self.save_cookies()?;
        }
        Ok(())
    }

    async fn load_page(&mut self) -> Result<()> {
        let html = self.http.get(APP_URL).send().await?.error_for_status()?.text().await?;
        self.at = page_value(&html, "SNlM0e").unwrap_or_default();
        self.build = page_value(&html, "cfb2h").unwrap_or_default();
        self.sid = page_value(&html, "FdrFJe").unwrap_or_default();
        if self.build.is_empty() {
            bail!("the Gemini page has no build label (cfb2h); the page may have changed");
        }
        Ok(())
    }

    /// Saves the login with the cookies Google just renewed.
    fn save_cookies(&mut self) -> Result<()> {
        let Some(login) = self.login.as_mut() else { return Ok(()) };
        for url in ["https://accounts.google.com/", APP_URL] {
            let Some(h) = self.jar.cookies(&url.parse()?) else { continue };
            for (k, v) in h.to_str().unwrap_or_default().split(';').filter_map(|kv| kv.trim().split_once('=')) {
                login.set_cookie(k, v);
            }
        }
        config::save_session(Channel::Gemini, login)?;
        Ok(())
    }

    /// What [`Gemini::connect`] needs to continue this conversation in another run;
    /// `null` before the first answer.
    pub fn state(&self) -> Value {
        if self.meta[0].as_str().is_none_or(str::is_empty) {
            return Value::Null;
        }
        json!({"metadata": self.meta})
    }

    /// Forget the conversation; the next question starts a new one.
    pub fn reset(&mut self) {
        self.meta = new_meta();
    }

    /// Asks `query` in the current conversation. Text goes to `on_delta` as it arrives;
    /// the whole answer is returned at the end.
    pub async fn ask(&mut self, query: &str, on_delta: &mut dyn FnMut(&str)) -> Result<Answer> {
        let reqid = self.reqid;
        self.reqid += 100_000;
        let id = uuid::Uuid::new_v4().to_string().to_uppercase();
        let inner = request_inner(query, &self.meta, &id, self.temporary);
        let f_req = serde_json::to_string(&json!([null, inner.to_string()]))?;
        let mut params = vec![("hl", LANGUAGE.to_string()), ("_reqid", reqid.to_string()), ("rt", "c".into())];
        params.push(("bl", self.build.clone()));
        if !self.sid.is_empty() {
            params.push(("f.sid", self.sid.clone()));
        }
        let resp = self
            .http
            .post(GENERATE_URL)
            .query(&params)
            .header("content-type", "application/x-www-form-urlencoded;charset=utf-8")
            .header("origin", "https://gemini.google.com")
            .header("referer", "https://gemini.google.com/")
            .header("x-same-domain", "1")
            .header("x-goog-ext-525005358-jspb", format!(r#"["{id}",1]"#))
            .form(&[("at", self.at.as_str()), ("f.req", f_req.as_str())])
            .send()
            .await
            .context("POST StreamGenerate")?;
        let status = resp.status();
        if !status.is_success() {
            if self.login.is_some() && (status.as_u16() == 401 || status.as_u16() == 403) {
                bail!("the Gemini login expired; {}", crate::login::hint(Channel::Gemini));
            }
            bail!("Gemini StreamGenerate failed: HTTP {status}");
        }
        let mut turn = Turn { meta: self.meta.clone(), ..Default::default() };
        let mut stream = resp.bytes_stream();
        let mut buf = Vec::new();
        while let Some(chunk) = stream.next().await {
            buf.extend_from_slice(&chunk?);
            while let Some(i) = buf.iter().position(|&b| b == b'\n') {
                let line: Vec<u8> = buf.drain(..=i).collect();
                turn.line(&String::from_utf8_lossy(&line), on_delta)?;
            }
        }
        turn.line(&String::from_utf8_lossy(&buf), on_delta)?;
        if turn.text.trim().is_empty() {
            bail!("empty answer");
        }
        self.meta = turn.meta;
        Ok(Answer { text: turn.text.trim().to_string(), ..Default::default() })
    }
}

/// The inner request array of `f.req`, as the web app sends it.
fn request_inner(query: &str, meta: &[Value], id: &str, temporary: bool) -> Value {
    let mut r = vec![Value::Null; 81];
    r[0] = json!([query, 0, null, null, null, null, 0]);
    r[1] = json!([LANGUAGE]);
    r[2] = json!(meta);
    r[6] = json!([1]);
    // Streaming.
    r[7] = json!(1);
    r[10] = json!(1);
    r[11] = json!(0);
    r[17] = json!([[0]]);
    r[18] = json!(0);
    r[27] = json!(1);
    r[30] = json!([4]);
    r[41] = json!([1]);
    if temporary {
        r[45] = json!(1);
    }
    r[53] = json!(0);
    r[59] = json!(id);
    r[61] = json!([]);
    r[68] = json!(1);
    r[79] = json!(1);
    r[80] = json!(1);
    Value::Array(r)
}

/// The string value of `"key":"…"` in the page.
fn page_value(html: &str, key: &str) -> Option<String> {
    let rest = &html[html.find(&format!("\"{key}\""))? + key.len() + 2..];
    let rest = rest.trim_start().strip_prefix(':')?.trim_start().strip_prefix('"')?;
    Some(rest[..rest.find('"')?].to_string())
}

/// Collects one answer from the stream.
#[derive(Default)]
struct Turn {
    meta: Vec<Value>,
    text: String,
}

impl Turn {
    /// Feeds one line of the reply; only the JSON lines matter.
    fn line(&mut self, line: &str, on_delta: &mut dyn FnMut(&str)) -> Result<()> {
        let line = line.trim();
        if !line.starts_with("[[") {
            return Ok(());
        }
        let parts: Value = serde_json::from_str(line).context("parse a Gemini stream line")?;
        for part in parts.as_array().into_iter().flatten() {
            self.part(part, on_delta)?;
        }
        Ok(())
    }

    fn part(&mut self, part: &Value, on_delta: &mut dyn FnMut(&str)) -> Result<()> {
        if part[0] != "wrb.fr" {
            return Ok(());
        }
        // An error has no payload, and `[code, null, message]` deep in slot 5.
        let err = &part[5][2][0][1];
        if let Some(code) = err[0].as_i64() {
            let msg = err[2].as_str().map_or_else(|| format!("error {code}"), str::to_string);
            match code {
                1037 => bail!("Gemini usage limit reached: {msg}"),
                1060 => bail!("Gemini does not answer from this network (region or IP): {msg}"),
                _ => bail!("Gemini error: {msg}"),
            }
        }
        let Some(payload) = part[2].as_str() else { return Ok(()) };
        let inner: Value = serde_json::from_str(payload).context("parse a Gemini reply")?;
        if let Some(m) = inner[1].as_array() {
            for (i, v) in m.iter().enumerate().take(10) {
                if !v.is_null() {
                    self.meta[i] = v.clone();
                }
            }
        }
        if let Some(context) = inner[25].as_str() {
            self.meta[9] = json!(context);
        }
        let cand = &inner[4][0];
        if let Some(rcid) = cand[0].as_str() {
            self.meta[2] = json!(rcid);
        }
        let Some(mut text) = cand[1][0].as_str() else { return Ok(()) };
        // A card's text is a placeholder link; the readable text is elsewhere.
        if text.starts_with("http://googleusercontent.com/card_content/") {
            text = cand[22][0].as_str().unwrap_or(text);
        }
        let text = strip_artifacts(text);
        match text.strip_prefix(self.text.as_str()) {
            Some(rest) if !rest.is_empty() => on_delta(rest),
            _ => {}
        }
        self.text = text;
        Ok(())
    }
}

/// Drops the `http://googleusercontent.com/<kind>/<n>` links Gemini leaves where an
/// attachment (image, card) goes, with the line breaks after them.
fn strip_artifacts(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    loop {
        let at = ["http://googleusercontent.com/", "https://googleusercontent.com/"]
            .iter()
            .filter_map(|p| rest.find(p).map(|i| (i, p.len())))
            .min();
        let Some((i, plen)) = at else { break };
        out.push_str(&rest[..i]);
        let tail = &rest[i + plen..];
        let end = tail.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '/')).unwrap_or(tail.len());
        let path = &tail[..end];
        let is_artifact = path.contains('/') && path.rsplit('/').next().is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
        if is_artifact {
            rest = tail[end..].trim_start_matches('\n');
        } else {
            out.push_str(&rest[i..i + plen + end]);
            rest = &tail[end..];
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A follow-up's stream as captured from a guest session (payloads shortened).
    const STREAM: &str = concat!(
        ")]}'\n\n177\n",
        r#"[["wrb.fr",null,"[null,[\"c_2670\",\"r_8063\"],{\"18\":\"r_8063\"}]"]]"#,
        "\n120\n",
        r#"[["wrb.fr",null,"[null,[\"c_2670\",\"r_8063\"],null,null,[[\"rc_f947\",[\"小\"],[]]]]"]]"#,
        "\n120\n",
        r#"[["wrb.fr",null,"[null,[\"c_2670\",\"r_8063\"],null,null,[[\"rc_f947\",[\"小明\\nhttp://googleusercontent.com/image_generation_content/0\\n\"],[]]]]"]]"#,
        "\n60\n",
        r#"[["wrb.fr",null,"[null,[\"c_2670\",\"r_8063\"],{\"44\":true}]"]]"#,
        "\n57\n",
        r#"[["di",15531],["af.httprm",15531,"-41456159556064722",6]]"#,
        "\n25\n",
        r#"[["e",9,null,null,18298]]"#,
        "\n",
    );

    #[test]
    fn parses_a_stream_and_keeps_the_conversation() {
        let mut t = Turn { meta: new_meta(), ..Default::default() };
        let mut deltas = vec![];
        for line in STREAM.split_inclusive('\n') {
            t.line(line, &mut |d| deltas.push(d.to_string())).unwrap();
        }
        assert_eq!(deltas, ["小", "明\n"]);
        assert_eq!(t.text.trim(), "小明");
        assert_eq!((t.meta[0].as_str(), t.meta[1].as_str(), t.meta[2].as_str()), (Some("c_2670"), Some("r_8063"), Some("rc_f947")));
        assert_eq!(t.meta[9], "", "unset slots keep their default");
    }

    #[test]
    fn errors_name_the_reason() {
        let line = r#"[["wrb.fr",null,null,null,null,[9,null,[["type.googleapis.com/assistant.boq.bard.application.BardErrorInfo",[1060,null,"Gemini 尚未在你所在的地区推出。（1060）"]]]]]]"#;
        let mut t = Turn { meta: new_meta(), ..Default::default() };
        let e = t.line(line, &mut |_| {}).unwrap_err().to_string();
        assert!(e.contains("region or IP") && e.contains("尚未在你所在的地区推出"), "{e}");
    }

    #[test]
    fn request_carries_the_question_and_metadata() {
        let mut meta = new_meta();
        meta[0] = json!("c_1");
        let r = request_inner("你好", &meta, "ID", true);
        assert_eq!(r.as_array().unwrap().len(), 81);
        assert_eq!(r[45], 1, "temporary chat");
        assert!(request_inner("你好", &meta, "ID", false)[45].is_null());
        assert_eq!((r[0][0].as_str(), r[2][0].as_str(), r[59].as_str()), (Some("你好"), Some("c_1"), Some("ID")));
        assert_eq!(r[7], 1, "streaming");
    }

    #[test]
    fn reads_page_values_and_strips_artifacts() {
        let html = r#"..."cfb2h":"boq_gemini_x","FdrFJe": "-626","SNlM0e":"AKx"..."#;
        assert_eq!(page_value(html, "cfb2h").as_deref(), Some("boq_gemini_x"));
        assert_eq!(page_value(html, "FdrFJe").as_deref(), Some("-626"));
        assert_eq!(page_value(html, "SNlM0e").as_deref(), Some("AKx"));
        assert_eq!(page_value(html, "nope"), None);
        assert_eq!(strip_artifacts("a http://googleusercontent.com/image_collection/image_retrieval/12\n\nb"), "a b");
        assert_eq!(strip_artifacts("see https://googleusercontent.com/about"), "see https://googleusercontent.com/about");
    }
}
