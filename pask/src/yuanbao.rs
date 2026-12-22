//! Client for the 元宝搜索 AI mode at https://so.qq.com/ (Tencent).
//!
//! Captured from the web page:
//! - `GET https://so.qq.com/` sets a `cuid` cookie; the page uses `cuid_<cuid>` as `uid`.
//! - `POST https://lizhiassistant.search.qq.com/browser_aimode/aimode/query_get`
//!   streams the answer as SSE. Reusing `session_id` keeps the conversation context
//!   on the server, which is how multi-turn works.
//! - Every request carries `verify = {salt, timestamp, sign}` (see [`sign`]).

use std::time::{SystemTime, UNIX_EPOCH};

use aes::cipher::{BlockEncryptMut, KeyIvInit, block_padding::Pkcs7};
use anyhow::{Context, Result, anyhow, bail};
use futures_util::StreamExt;
use md5::{Digest as _, Md5};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::Sha256;

use crate::{Answer, USER_AGENT};

const HOME_URL: &str = "https://so.qq.com/";
const QUERY_URL: &str = "https://lizhiassistant.search.qq.com/browser_aimode/aimode/query_get";
/// Hard-coded in the page bundle as the fallback of `NEXT_PUBLIC_AIMODE_AUTH_TOKEN`.
const AUTH_TOKEN: &str = concat!("aimode_token_", "1739178536");

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct Verify {
    pub salt: String,
    pub timestamp: u64,
    pub sign: String,
}

/// Port of `generateAuthSign` from the page bundle:
/// `AES-256-CBC(key = SHA256(token), iv = salt, plaintext = md5_hex(data) + salt_hex + ts)`.
/// For `query_get`, `data` is the query text.
pub fn sign(data: &str, salt: [u8; 16], timestamp: u64) -> Verify {
    let salt_hex = hex::encode(salt);
    let plaintext = format!("{}{salt_hex}{timestamp}", hex::encode(Md5::digest(data)));
    let key: [u8; 32] = Sha256::digest(AUTH_TOKEN).into();
    let mut buf = plaintext.into_bytes();
    let len = buf.len();
    buf.resize(len + 16, 0);
    let ciphertext = cbc::Encryptor::<aes::Aes256>::new(&key.into(), &salt.into())
        .encrypt_padded_mut::<Pkcs7>(&mut buf, len)
        .expect("buffer has room for one padding block");
    Verify { salt: salt_hex, timestamp, sign: hex::encode(ciphertext) }
}

fn sign_now(data: &str) -> Verify {
    let mut salt = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut salt);
    let ts = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    sign(data, salt, ts)
}

#[derive(Deserialize)]
struct AntiCrawl {
    status: String,
    #[serde(default)]
    hit_msg: Value,
}

pub struct Yuanbao {
    http: reqwest::Client,
    uid: String,
    session_id: String,
}

impl Yuanbao {
    /// Fetches a fresh `cuid` from so.qq.com and starts a new conversation.
    pub async fn connect() -> Result<Self> {
        let http = reqwest::Client::builder().user_agent(USER_AGENT).build()?;
        let resp = http.get(HOME_URL).send().await.context("GET so.qq.com")?;
        let cuid = resp
            .headers()
            .get_all(reqwest::header::SET_COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .find_map(|c| c.strip_prefix("cuid=").map(|rest| rest.split(';').next().unwrap_or("")))
            .filter(|c| !c.is_empty())
            .ok_or_else(|| anyhow!("so.qq.com did not set a cuid cookie"))?
            .to_string();
        Ok(Self { http, uid: format!("cuid_{cuid}"), session_id: new_id() })
    }

    /// Continues a conversation saved by [`Yuanbao::state`] in an earlier run.
    pub fn resume(state: &Value) -> Result<Self> {
        let field = |k: &str| state[k].as_str().filter(|v| !v.is_empty()).map(str::to_string);
        let (Some(uid), Some(session_id)) = (field("uid"), field("session_id")) else {
            bail!("元宝 resume state needs uid and session_id");
        };
        let http = reqwest::Client::builder().user_agent(USER_AGENT).build()?;
        Ok(Self { http, uid, session_id })
    }

    /// What [`Yuanbao::resume`] needs to continue this conversation in another run.
    pub fn state(&self) -> Value {
        json!({"uid": self.uid, "session_id": self.session_id})
    }

    /// Forget the conversation; the next question starts a new session.
    pub fn reset(&mut self) {
        self.session_id = new_id();
    }

    /// Asks `query` within the current session. Text goes to `on_delta` as it arrives;
    /// the whole answer is returned at the end.
    pub async fn ask(&mut self, query: &str, on_delta: &mut dyn FnMut(&str)) -> Result<Answer> {
        let body = json!({
            "session_id": self.session_id,
            "stream": true,
            "uid": self.uid,
            "qinfo": null,
            "query": query,
            "enable_enhancement": true,
            "model": "deepseek-v3",
            "ext": {
                "SupportedTypes": "waterproof",
                "request_id": new_id(),
                "page_uid": self.session_id,
                "ua_platform": "Mac",
                "user_id": self.uid,
                "if_app": 0,
                "qimei36": "",
                "qua2": "",
                "request_from": "aim",
                "if_cookie": 1,
                "source": "",
                "entry_time": "",
                "entry_scene": "",
                "h38": "",
                "h42": "",
                "uskey": "",
                "regen_query_id": -1,
                "neo_sphere": "outer",
                "need_dsh": false,
                "guid": ""
            },
            "verify": sign_now(query),
        });
        let resp = self
            .http
            .post(QUERY_URL)
            .header("accept", "text/event-stream")
            .header("origin", "https://so.qq.com")
            .header("referer", HOME_URL)
            .json(&body)
            .send()
            .await
            .context("POST query_get")?
            .error_for_status()?;

        let mut stream = resp.bytes_stream();
        let mut buf: Vec<u8> = Vec::new();
        let mut answer = Answer::default();
        while let Some(chunk) = stream.next().await {
            buf.extend_from_slice(&chunk?);
            // Split on '\n' at the byte level so multi-byte UTF-8 chars never get cut.
            while let Some(pos) = buf.iter().position(|&b| b == b'\n') {
                let line: Vec<u8> = buf.drain(..=pos).collect();
                let line = String::from_utf8_lossy(&line);
                handle_line(line.trim(), &mut answer, on_delta)?;
            }
        }
        handle_line(String::from_utf8_lossy(&buf).trim(), &mut answer, on_delta)?;
        answer.text = answer.text.trim().to_string();
        if answer.text.is_empty() {
            bail!("empty answer");
        }
        Ok(answer)
    }
}

/// Handles one SSE line: text goes to `answer.text` and `on_delta`, follow-ups to `answer.related`.
fn handle_line(line: &str, answer: &mut Answer, on_delta: &mut dyn FnMut(&str)) -> Result<()> {
    if line.is_empty() {
        return Ok(());
    }
    // Errors such as a bad sign come back as a bare JSON line without `data:`.
    let payload = line.strip_prefix("data:").map(str::trim).unwrap_or(line);
    let Ok(v) = serde_json::from_str::<Value>(payload) else {
        return Ok(());
    };
    if let Some(code) = v.get("ret_code").and_then(Value::as_i64)
        && code != 0
    {
        bail!("server error {code}: {}", v["message"].as_str().unwrap_or("unknown"));
    }
    match v.get("data_type").and_then(Value::as_str) {
        Some("anti_crawl") => {
            let ac: AntiCrawl = serde_json::from_value(v["data"].clone())?;
            if ac.status != "pass" {
                let tip = ac.hit_msg["biz_tips_content"].as_str().unwrap_or("");
                bail!("blocked by anti-crawl (status: {}) {tip}", ac.status);
            }
        }
        Some("afu") => {
            answer.related = v["data"]
                .as_array()
                .map(|a| a.iter().filter_map(|s| s.as_str().map(String::from)).collect())
                .unwrap_or_default();
        }
        _ => {
            if let Some(text) = v["choices"][0]["delta"]["content"].as_str()
                && !text.is_empty()
            {
                answer.text.push_str(text);
                on_delta(text);
            }
        }
    }
    Ok(())
}

fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resume_round_trips_state() {
        let yb = Yuanbao::resume(&serde_json::json!({"uid": "cuid_1", "session_id": "s-1"})).unwrap();
        assert_eq!(yb.state(), serde_json::json!({"uid": "cuid_1", "session_id": "s-1"}));
        assert!(Yuanbao::resume(&serde_json::json!({"uid": "cuid_1"})).is_err());
    }

    /// Values captured from a real browser request for this query.
    #[test]
    fn sign_matches_browser() {
        let salt: [u8; 16] = hex::decode("07d0148c5bec282d786aad9481f0e077").unwrap().try_into().unwrap();
        let v = sign("Rust 的所有权是什么", salt, 1797866518);
        assert_eq!(
            v.sign,
            "4bb6ded74770bdfe8f58e264d5e17dafff5b2ee33da0b95d35ced3776a3a7df0b2f8a8b8d9c6d4acbc3edebf02e0d9d49ce46db76f561bfea9b7d074689ad6571341dfad059033684b62d011d32f6043"
        );
    }

    #[test]
    fn parses_stream_lines() {
        let mut answer = Answer::default();
        let mut deltas = vec![];
        let mut on = |t: &str| deltas.push(t.to_string());
        let lines = [
            r#"data: {"data_type": "anti_crawl", "data": {"status": "pass", "hit_msg": {}}}"#,
            r#"data: {"choices":[{"delta":{"content":"你","role":"assistant"}}]}"#,
            r#"data: {"choices":[{"delta":{"content":"好","role":"assistant"}}]}"#,
            r#"data: {"data_type":"afu","data":["a","b"]}"#,
        ];
        for l in lines {
            handle_line(l, &mut answer, &mut on).unwrap();
        }
        let err = r#"{"ret_code": -1, "message": "authentication failed"}"#;
        assert!(handle_line(err, &mut answer, &mut on).is_err());
        let blocked = r#"data: {"data_type": "anti_crawl", "data": {"status": "verify", "hit_msg": {}}}"#;
        assert!(handle_line(blocked, &mut answer, &mut on).is_err());
        assert_eq!(deltas, ["你", "好"]);
        assert_eq!(answer.text, "你好");
        assert_eq!(answer.related, vec!["a", "b"]);
    }
}
