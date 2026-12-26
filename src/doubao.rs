//! 豆包 (www.doubao.com), logged in via `pask login doubao`.
//!
//! Uses Doubao's web SSE endpoint (`POST /samantha/chat/completion`) with the cookies saved
//! from a logged-in browser session (`sessionid`, `ttwid`, `passport_csrf_token`, ...).
//! No proof-of-work or signature bypass is used; if the session expires or triggers
//! risk-control verification, pask surfaces the error directly.

use anyhow::{Context, Result, anyhow, bail};
use futures_util::StreamExt;
use hmac::{Hmac, Mac};
use reqwest::StatusCode;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::config::Session;
use crate::{Answer, Channel, Image, USER_AGENT};

const ORIGIN: &str = "https://www.doubao.com";
const REFERER: &str = "https://www.doubao.com/chat/";
const COMPLETION_URL: &str = "https://www.doubao.com/samantha/chat/completion";
const PREPARE_UPLOAD_URL: &str = "https://www.doubao.com/alice/resource/prepare_upload";
/// The page's same-origin proxy of the ImageX OpenAPI (`imagex.bytedanceapi.com`).
const IMAGEX_URL: &str = "https://www.doubao.com/top/v1";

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

    /// Asks `query`, with `images`, in the current conversation, streaming text deltas
    /// to `on_delta`.
    pub async fn ask(&mut self, query: &str, images: &[Image], on_delta: &mut dyn FnMut(&str)) -> Result<Answer> {
        let mut uploaded = Vec::new();
        if !images.is_empty() {
            let token = self.prepare_upload().await?;
            for img in images {
                uploaded.push(self.upload(&token, img).await.with_context(|| format!("upload {} to 豆包", img.name))?);
            }
        }
        let local_conv_id = self
            .local_conversation_id
            .get_or_insert_with(|| format!("local_{}", uuid::Uuid::new_v4().simple()))
            .clone();
        let body =
            request_body(query, &uploaded, self.conversation_id.as_deref(), &local_conv_id, self.bot_id.as_deref());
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
            return Err(http_error(status, &text));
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

    /// `prepare_upload`: the ImageX service id and a temporary key (valid for an hour).
    async fn prepare_upload(&self) -> Result<UploadToken> {
        let mut req = self
            .http
            .post(PREPARE_UPLOAD_URL)
            .query(&query_params(self.ms_token.as_deref()))
            .header("cookie", &self.cookie)
            .header("origin", ORIGIN)
            .header("referer", REFERER)
            .header("agw-js-conv", "str")
            .json(&json!({"tenant_id": "5", "scene_id": "5", "resource_type": 2}));
        if let Some(csrf) = &self.csrf_token {
            req = req.header("x-tt-passport-csrf-token", csrf);
        }
        let v: Value = req.send().await.context("POST prepare_upload")?.json().await.context("prepare_upload reply")?;
        check_json_error(&v.to_string())?;
        UploadToken::from_reply(&v)
    }

    /// Uploads `img` to ImageX as the page does: `ApplyImageUpload` gives a store URI
    /// and an upload host, the bytes go there, and `CommitImageUpload` finishes it.
    async fn upload(&self, token: &UploadToken, img: &Image) -> Result<UploadedImage> {
        let apply = [
            ("Action", "ApplyImageUpload".to_string()),
            ("Version", "2018-08-01".to_string()),
            ("ServiceId", token.service_id.clone()),
            ("NeedFallback", "true".to_string()),
            ("FileSize", img.bytes.len().to_string()),
            ("FileExtension", format!(".{}", img.ext())),
            ("s", uuid::Uuid::new_v4().simple().to_string()[..11].to_string()),
        ];
        let v = self.imagex(token, "GET", &apply, None).await.context("ApplyImageUpload")?;
        let addr = &v["Result"]["UploadAddress"];
        let store = &addr["StoreInfos"][0];
        let (Some(uri), Some(auth), Some(host), Some(session_key)) = (
            store["StoreUri"].as_str(),
            store["Auth"].as_str(),
            addr["UploadHosts"][0].as_str(),
            addr["SessionKey"].as_str(),
        ) else {
            bail!("ApplyImageUpload gave no upload address: {}", short(&v));
        };

        let resp: Value = self
            .http
            .post(format!("https://{host}/upload/v1/{uri}"))
            .header("authorization", auth)
            .header("content-crc32", format!("{:08x}", crc32fast::hash(&img.bytes)))
            .header("content-type", "application/octet-stream")
            .header("content-disposition", "attachment; filename=\"undefined\"")
            .header("origin", ORIGIN)
            .header("referer", "https://www.doubao.com/")
            .body(img.bytes.clone())
            .send()
            .await
            .context("upload the image bytes")?
            .json()
            .await
            .context("image upload reply")?;
        if resp["code"].as_i64() != Some(2000) {
            bail!("image upload failed: {}", short(&resp));
        }

        let commit = [
            ("Action", "CommitImageUpload".to_string()),
            ("Version", "2018-08-01".to_string()),
            ("ServiceId", token.service_id.clone()),
        ];
        let body = json!({ "SessionKey": session_key }).to_string();
        let v = self.imagex(token, "POST", &commit, Some(&body)).await.context("CommitImageUpload")?;
        UploadedImage::from_commit(&v, img)
    }

    /// One ImageX OpenAPI call through the page's proxy, signed with the temporary key.
    async fn imagex(&self, token: &UploadToken, method: &str, query: &[(&str, String)], body: Option<&str>) -> Result<Value> {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let headers = sigv4(token, method, query, body, now);
        let mut req = match body {
            Some(b) => self.http.post(IMAGEX_URL).header("content-type", "application/json").body(b.to_string()),
            None => self.http.get(IMAGEX_URL),
        };
        req = req.query(query).header("cookie", &self.cookie).header("origin", ORIGIN).header("referer", REFERER);
        for (k, v) in headers {
            req = req.header(k, v);
        }
        let v: Value = req.send().await?.json().await?;
        if let Some(err) = v["ResponseMetadata"].get("Error") {
            bail!("ImageX error: {}", short(err));
        }
        Ok(v)
    }
}

/// The temporary ImageX key `prepare_upload` hands out.
struct UploadToken {
    service_id: String,
    access_key: String,
    secret_key: String,
    session_token: String,
}

impl UploadToken {
    fn from_reply(v: &Value) -> Result<Self> {
        let d = &v["data"];
        let t = &d["upload_auth_token"];
        let field = |x: &Value| x.as_str().filter(|s| !s.is_empty()).map(str::to_string);
        match (field(&d["service_id"]), field(&t["access_key"]), field(&t["secret_key"]), field(&t["session_token"])) {
            (Some(service_id), Some(access_key), Some(secret_key), Some(session_token)) => {
                Ok(Self { service_id, access_key, secret_key, session_token })
            }
            _ => bail!("prepare_upload gave no upload key"),
        }
    }
}

/// An image stored on ImageX, as the chat message refers to it.
#[derive(Debug, PartialEq)]
struct UploadedImage {
    name: String,
    uri: String,
    width: i64,
    height: i64,
    format: String,
}

impl UploadedImage {
    fn from_commit(v: &Value, img: &Image) -> Result<Self> {
        let r = &v["Result"];
        let Some(uri) = r["Results"][0]["Uri"].as_str().filter(|s| !s.is_empty()) else {
            bail!("CommitImageUpload gave no uri: {}", short(v));
        };
        let p = &r["PluginResult"][0];
        Ok(Self {
            name: img.name.clone(),
            uri: uri.to_string(),
            width: p["ImageWidth"].as_i64().unwrap_or(0),
            height: p["ImageHeight"].as_i64().unwrap_or(0),
            format: p["ImageFormat"].as_str().map_or_else(|| img.ext(), str::to_string),
        })
    }
}

/// The headers of an AWS Signature V4 (`AWS4-HMAC-SHA256`) request to ImageX in
/// `cn-north-1`, as the page signs them: `x-amz-date`, `x-amz-security-token` and, with
/// a body, `x-amz-content-sha256`. The host is not signed.
fn sigv4(token: &UploadToken, method: &str, query: &[(&str, String)], body: Option<&str>, now: u64) -> Vec<(&'static str, String)> {
    let amz_date = amz_date(now);
    let date = &amz_date[..8];
    let payload_hash = hex::encode(Sha256::digest(body.unwrap_or("").as_bytes()));
    let mut headers = vec![("x-amz-date", amz_date.clone()), ("x-amz-security-token", token.session_token.clone())];
    if body.is_some() {
        headers.insert(0, ("x-amz-content-sha256", payload_hash.clone()));
    }
    let mut pairs: Vec<(String, String)> = query.iter().map(|(k, v)| (uri_encode(k), uri_encode(v))).collect();
    pairs.sort();
    let canonical_query = pairs.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("&");
    let canonical_headers: String = headers.iter().map(|(k, v)| format!("{k}:{}\n", v.trim())).collect();
    let signed_headers = headers.iter().map(|(k, _)| *k).collect::<Vec<_>>().join(";");
    let canonical = format!("{method}\n/top/v1\n{canonical_query}\n{canonical_headers}\n{signed_headers}\n{payload_hash}");
    let scope = format!("{date}/cn-north-1/imagex/aws4_request");
    let to_sign = format!("AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{}", hex::encode(Sha256::digest(canonical.as_bytes())));
    let key = signing_key(&token.secret_key, date, "cn-north-1", "imagex");
    let signature = hex::encode(hmac_sha256(&key, to_sign.as_bytes()));
    headers.push((
        "authorization",
        format!(
            "AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={signed_headers}, Signature={signature}",
            token.access_key
        ),
    ));
    headers
}

/// SigV4's key for one day, region and service.
fn signing_key(secret: &str, date: &str, region: &str, service: &str) -> Vec<u8> {
    let mut key = format!("AWS4{secret}").into_bytes();
    for part in [date, region, service, "aws4_request"] {
        key = hmac_sha256(&key, part.as_bytes());
    }
    key
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC takes a key of any length");
    mac.update(data);
    mac.finalize().into_bytes().to_vec()
}

/// RFC 3986 encoding of everything but the unreserved characters, as SigV4 wants.
fn uri_encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// `YYYYMMDDTHHMMSSZ` in UTC for Unix seconds `t`.
fn amz_date(t: u64) -> String {
    let (days, secs) = (t / 86_400, t % 86_400);
    // Howard Hinnant's days-to-civil.
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}{m:02}{d:02}T{:02}{:02}{:02}Z", secs / 3600, secs % 3600 / 60, secs % 60)
}

/// A reply cut short for an error message.
fn short(v: &Value) -> String {
    v.to_string().chars().take(200).collect()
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

fn request_body(
    query: &str,
    images: &[UploadedImage],
    conversation_id: Option<&str>,
    local_conversation_id: &str,
    bot_id: Option<&str>,
) -> Value {
    let is_new = conversation_id.is_none();
    let content = json!({ "text": query }).to_string();
    let attachments: Vec<Value> = images
        .iter()
        .map(|img| {
            json!({
                "type": "image",
                "key": img.uri,
                "extra": {"refer_types": "overall"},
                "identifier": uuid::Uuid::new_v4().to_string(),
            })
        })
        .collect();
    let mut body = json!({
        "messages": [
            {
                "content": content,
                "content_type": 2001,
                "attachments": attachments,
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
        if event_type == 0 {
            return check_error_code(v);
        }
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
                let code = error_code(&event_data).or_else(|| error_code(v));
                let msg = error_message(&event_data)
                    .or_else(|| error_message(v))
                    .or_else(|| event_data.as_str())
                    .or_else(|| v["event_data"].as_str().filter(|_| event_data.is_null()));
                Err(response_error(code, msg, None))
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

fn error_code(v: &Value) -> Option<i64> {
    [&v["code"], &v["error_code"]]
        .into_iter()
        .filter_map(|v| v.as_i64().or_else(|| v.as_str()?.parse().ok()))
        .find(|&code| code != 0)
}

fn error_message(v: &Value) -> Option<&str> {
    [&v["msg"], &v["message"]]
        .into_iter()
        .filter_map(Value::as_str)
        .map(str::trim)
        .find(|msg| !msg.is_empty())
}

fn check_json_error(raw: &str) -> Result<()> {
    match serde_json::from_str::<Value>(raw) {
        Ok(v) => check_error_code(&v),
        Err(_) => Ok(()),
    }
}

fn check_error_code(v: &Value) -> Result<()> {
    match error_code(v) {
        Some(code) => Err(response_error(Some(code), error_message(v), None)),
        None => Ok(()),
    }
}

fn parse_gateway_error(raw: &str) -> anyhow::Error {
    match serde_json::from_str::<Value>(raw) {
        Ok(v) => response_error(error_code(&v), error_message(&v).or_else(|| v.as_str()), None),
        Err(_) => response_error(None, Some(raw), None),
    }
}

fn http_error(status: StatusCode, raw: &str) -> anyhow::Error {
    let body: Value = serde_json::from_str(raw).unwrap_or(Value::Null);
    response_error(error_code(&body), error_message(&body), Some(status))
}

fn response_error(code: Option<i64>, msg: Option<&str>, status: Option<StatusCode>) -> anyhow::Error {
    let msg = msg.map(str::trim).filter(|msg| !msg.is_empty());
    // The gateway can wrap a business code as `ErrorX:code=…` in its message.
    let code = code.or_else(|| {
        let (_, rest) = msg?.split_once("ErrorX:code=")?;
        let end = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
        rest[..end].parse().ok()
    });
    let lower_msg = msg.unwrap_or_default().to_ascii_lowercase();
    let (title, advice) = if code.is_some_and(|n| RISK_CONTROL_CODES.contains(&n)) {
        ("需要风控验证", "请在浏览器中完成验证后再试。")
    } else if code.is_some_and(|n| AUTH_EXPIRED_CODES.contains(&n))
        || status == Some(StatusCode::UNAUTHORIZED)
        || (code.is_none() && matches!(lower_msg.as_str(), "user invalid" | "login invalid"))
    {
        ("登录已失效", "请在 Pask 里重新登录豆包，或运行 `pask login doubao` 后再试。")
    } else if status == Some(StatusCode::TOO_MANY_REQUESTS) {
        ("请求过于频繁", "请稍后再试，避免连续重试。")
    } else if ["rate limit", "rate_limit", "ratelimited", "too many requests"]
        .iter()
        .any(|phrase| lower_msg.contains(phrase))
    {
        ("请求受限", "无法判断是否是登录过期。请稍后再试；如果持续出现，可到豆包网页版确认会话是否正常。")
    } else if status == Some(StatusCode::FORBIDDEN) {
        ("拒绝了请求", "请在豆包网页版检查登录状态和是否需要验证。")
    } else {
        ("请求失败", "")
    };

    let mut details = Vec::new();
    if let Some(status) = status {
        details.push(format!("HTTP {}", status.as_u16()));
    }
    if let Some(code) = code {
        details.push(format!("业务码 {code}"));
    }
    if let Some(msg) = msg {
        details.push(msg.chars().take(200).collect());
    }
    let details = if details.is_empty() { String::new() } else { format!("（{}）", details.join("；")) };
    anyhow!("豆包{title}{details}。{advice}")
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
        let first = request_body("你好", &[], None, "local_1", None);
        assert_eq!(first["conversation_id"], "0");
        assert_eq!(first["completion_option"]["need_create_conversation"], true);
        assert!(first.get("bot_id").is_none());
        let content: Value = serde_json::from_str(first["messages"][0]["content"].as_str().unwrap()).unwrap();
        assert_eq!(content["text"], "你好");

        let next = request_body("举个例子", &[], Some("conv_42"), "local_1", Some("7338286299411103781"));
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
        assert!(msg.contains("登录已失效"));
        assert!(msg.contains("业务码 710012000"));
        assert!(msg.contains("pask login doubao"));

        let mut turn2 = Turn::new(None, None);
        let err2 = turn2
            .feed(r#"{"code":710012001,"msg":"登录已过期，请重新登录","message":"login invalid"}"#, &mut |_| {})
            .unwrap_err();
        assert!(err2.to_string().contains("业务码 710012001"));
        assert!(err2.to_string().contains("pask login doubao"));

        let mut turn3 = Turn::new(None, None);
        let err3 = turn3.feed(r#"{"code":710022004,"msg":"verify required"}"#, &mut |_| {}).unwrap_err();
        assert!(err3.to_string().contains("在浏览器中完成验证"));
    }

    #[test]
    fn stream_rate_limit_without_code_does_not_claim_login_expired() {
        let mut turn = Turn::new(None, None);
        turn.feed("event: message", &mut |_| {}).unwrap();
        let err = turn
            .feed(
                r#"data: {"event_type":2005,"event_data":"{\"message\":\"rate limited\"}"}"#,
                &mut |_| panic!("an error is not a delta"),
            )
            .unwrap_err()
            .to_string();
        assert!(err.contains("rate limited"), "{err}");
        assert!(err.contains("无法判断是否是登录过期"), "{err}");
        assert!(err.contains("稍后"), "{err}");
        assert!(!err.contains("业务码 2005"), "{err}");
    }

    #[test]
    fn known_business_codes_take_priority_over_rate_limited_text() {
        for (frame, code, advice) in [
            (
                r#"data: {"event_type":2005,"event_data":"{\"code\":\"710022004\",\"message\":\"rate limited\"}"}"#,
                "710022004",
                "在浏览器中完成验证",
            ),
            (
                r#"data: {"event_type":2005,"event_data":{"code":710012001,"msg":"login invalid"}}"#,
                "710012001",
                "pask login doubao",
            ),
            (
                r#"data: {"code":"710022002","message":"verify required"}"#,
                "710022002",
                "在浏览器中完成验证",
            ),
            (
                r#"data: {"event_type":2005,"code":123456,"event_data":"unexpected error"}"#,
                "123456",
                "unexpected error",
            ),
        ] {
            let mut turn = Turn::new(None, None);
            turn.feed("event: message", &mut |_| {}).unwrap();
            let err = turn.feed(frame, &mut |_| {}).unwrap_err().to_string();
            assert!(err.contains(&format!("业务码 {code}")), "{err}");
            assert!(err.contains(advice), "{err}");
        }
    }

    #[test]
    fn completion_http_errors_distinguish_throttling_from_authentication() {
        for (status, body, title, advice) in [
            (StatusCode::TOO_MANY_REQUESTS, "", "请求过于频繁", "请稍后再试"),
            (StatusCode::UNAUTHORIZED, "", "登录已失效", "pask login doubao"),
            (StatusCode::FORBIDDEN, "", "拒绝了请求", "检查登录状态"),
            (
                StatusCode::FORBIDDEN,
                r#"{"error_code":"710022004","message":"rate limited"}"#,
                "需要风控验证",
                "业务码 710022004",
            ),
        ] {
            let err = http_error(status, body).to_string();
            assert!(err.contains(&format!("HTTP {}", status.as_u16())), "{err}");
            assert!(err.contains(title) && err.contains(advice), "{err}");
        }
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

    /// The example in AWS's "Create a signing key" documentation.
    #[test]
    fn signing_key_matches_aws_example() {
        let key = signing_key("wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY", "20120215", "us-east-1", "iam");
        assert_eq!(hex::encode(key), "f4780e2d9f65fa895f9c67b32ce1baf0b0d8a43505a000a1a9e090d414db404d");
    }

    #[test]
    fn formats_amz_dates() {
        assert_eq!(amz_date(0), "19700101T000000Z");
        // 2026-12-25 08:07:55 UTC, the `x-amz-date` of a captured ApplyImageUpload.
        assert_eq!(amz_date(1_798_186_075), "20261225T080755Z");
        assert_eq!(amz_date(951_782_400), "20000229T000000Z");
    }

    #[test]
    fn signs_imagex_requests_as_the_page_does() {
        let token = UploadToken {
            service_id: "a9rns2rl98".into(),
            access_key: "test-access".into(),
            secret_key: "test-secret".into(),
            session_token: "test-session".into(),
        };
        let query = [("Action", "ApplyImageUpload".to_string()), ("Version", "2018-08-01".to_string())];
        let get = sigv4(&token, "GET", &query, None, 1_798_186_075);
        let names: Vec<&str> = get.iter().map(|(k, _)| *k).collect();
        assert_eq!(names, ["x-amz-date", "x-amz-security-token", "authorization"]);
        let auth = &get[2].1;
        assert!(auth.starts_with("AWS4-HMAC-SHA256 Credential=test-access/20261225/cn-north-1/imagex/aws4_request, "));
        assert!(auth.contains("SignedHeaders=x-amz-date;x-amz-security-token, Signature="));

        let post = sigv4(&token, "POST", &query, Some("{}"), 1_798_186_075);
        assert_eq!(post[0], ("x-amz-content-sha256", hex::encode(Sha256::digest(b"{}"))));
        assert!(post[3].1.contains("SignedHeaders=x-amz-content-sha256;x-amz-date;x-amz-security-token,"));
        // The signature covers the query: another value signs differently.
        let other = sigv4(&token, "GET", &[("Action", "Other".to_string())], None, 1_798_186_075);
        assert_ne!(get[2].1, other[2].1);
    }

    #[test]
    fn reads_upload_replies() {
        // The shapes of captured replies (December 2026), with the keys replaced.
        let prepare = json!({"code": 0, "msg": "", "data": {"service_id": "a9rns2rl98", "upload_path_prefix": "rc/pc/bot-chat", "upload_host": "imagex.bytedanceapi.com", "upload_auth_token": {"access_key": "AK", "secret_key": "SK", "session_token": "ST", "expired_time": "2026-12-25T17:07:56+08:00"}}});
        let token = UploadToken::from_reply(&prepare).unwrap();
        assert_eq!((token.service_id.as_str(), token.session_token.as_str()), ("a9rns2rl98", "ST"));
        assert!(UploadToken::from_reply(&json!({"code": 0, "data": {}})).is_err());

        let commit = json!({"ResponseMetadata": {"Action": "CommitImageUpload"}, "Result": {"Results": [{"Uri": "tos-cn-i-a9rns2rl98/bee23c266f6c4f3f870cea065fbbb7c1.png", "UriStatus": 2000}], "PluginResult": [{"ImageUri": "tos-cn-i-a9rns2rl98/bee23c266f6c4f3f870cea065fbbb7c1.png", "ImageWidth": 400, "ImageHeight": 300, "ImageFormat": "png", "ImageSize": 1606}]}});
        let img = Image { name: "shapes.png".into(), bytes: vec![] };
        let up = UploadedImage::from_commit(&commit, &img).unwrap();
        assert_eq!(
            up,
            UploadedImage {
                name: "shapes.png".into(),
                uri: "tos-cn-i-a9rns2rl98/bee23c266f6c4f3f870cea065fbbb7c1.png".into(),
                width: 400,
                height: 300,
                format: "png".into(),
            }
        );
        assert!(UploadedImage::from_commit(&json!({"Result": {"Results": []}}), &img).is_err());
    }

    #[test]
    fn request_body_attaches_uploaded_images() {
        let img = UploadedImage { name: "a.png".into(), uri: "tos-cn-i-x/abc.png".into(), width: 1, height: 1, format: "png".into() };
        let body = request_body("图片里是什么", &[img], None, "local_1", None);
        let att = &body["messages"][0]["attachments"][0];
        assert_eq!(att["type"], "image");
        assert_eq!(att["key"], "tos-cn-i-x/abc.png");
        assert_eq!(att["extra"]["refer_types"], "overall");
        assert!(att["identifier"].as_str().is_some_and(|s| !s.is_empty()));
        assert_eq!(request_body("q", &[], None, "l", None)["messages"][0]["attachments"], json!([]));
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
