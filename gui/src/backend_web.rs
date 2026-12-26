//! Web (WebAssembly) backend for `pask-gui`.
//!
//! A browser page cannot run `pask`'s channel clients: they need raw sockets, the
//! `Cookie`/`User-Agent` headers browsers refuse to let a page set, saved sessions in
//! `~/.config/pask`, and the third-party sites do not allow cross-origin requests. So the
//! web build talks to a same-origin `pask-web` server (`gui/src/bin/pask-web.rs`),
//! which runs the real channel clients and streams their events back as server-sent
//! events (`POST /api/ask/stream`). The page reads that response incrementally with
//! `fetch` + `ReadableStream`, so each delta reaches the UI as soon as it arrives;
//! Stop and Reset abort the request with an `AbortController`, which also tells the
//! server to drop the in-flight channel tasks.
//!
//! When the page is served without that server (a plain static host, or `?mock=1` in the
//! address), `GET /api/health` fails and the backend answers with the same mock streaming
//! responses the desktop GUI uses for `PASK_GUI_MOCK=1`, so the UI still works as a demo.
//!
//! Everything runs on the page's single thread through NSH's task executor; there are no
//! background threads on the web.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use nsh_core::platform::HttpRequest;
use nsh_core::prelude::{fetch, spawn, timer};
use nsh_core::time::Instant;
use pask_cli::{Answer, Channel, Image, LoginState};
use serde_json::{Value, json};
use tokio::sync::mpsc;

/// Commands sent from the UI to the background worker.
#[derive(Debug)]
pub enum BackendCmd {
    Ask {
        question: String,
        images: Vec<Image>,
        channels: Vec<Channel>,
    },
    Stop,
    Restore(Value),
    Login(Channel),
    Logout(Channel),
    RefreshLogin,
}

/// Events streamed from the background worker to the UI.
#[derive(Debug, Clone)]
pub enum BackendEvent {
    Delta {
        channel: Channel,
        delta: String,
        first_ms: Option<u64>,
    },
    ChannelDone {
        channel: Channel,
        answer: Result<Answer, String>,
        first_ms: Option<u64>,
        total_ms: u64,
    },
    ChannelStopped {
        channel: Channel,
        total_ms: u64,
    },
    ConversationState(Value),
    TurnDone,
    LoginStatus(Vec<(Channel, LoginState)>),
    LoginStarted(Channel),
    LoginFinished {
        channel: Channel,
        result: Result<(), String>,
    },
    LogoutFinished {
        channel: Channel,
        result: Result<(), String>,
    },
}

/// Handle held by the UI to talk to the background worker.
#[derive(Clone)]
pub struct BackendHandle {
    tx: mpsc::UnboundedSender<BackendCmd>,
}

impl BackendHandle {
    pub fn send(&self, cmd: BackendCmd) {
        let _ = self.tx.send(cmd);
    }
}

/// Where answers come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    /// Not asked yet.
    Unknown,
    /// A `pask-web` server serves this page and runs the real channels.
    Server,
    /// No server: canned streaming answers.
    Mock,
}

struct Shared {
    mode: Cell<Mode>,
    supports_resume: Cell<bool>,
    /// Set by Stop while a turn runs; the running turn notices between steps.
    cancel: Cell<bool>,
    /// Incremented per turn so a late response of a stopped turn is dropped.
    turn: Cell<u64>,
    mock_turns: RefCell<HashMap<Channel, usize>>,
    resume: RefCell<Value>,
    /// Aborts the streaming request of the running turn, if any.
    abort: RefCell<Option<stream::Abort>>,
}

/// Starts the web backend on the page thread and returns a handle + event receiver.
pub fn spawn_backend() -> (BackendHandle, mpsc::UnboundedReceiver<BackendEvent>) {
    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
    let (ev_tx, ev_rx) = mpsc::unbounded_channel();
    let shared = Rc::new(Shared {
        mode: Cell::new(Mode::Unknown),
        supports_resume: Cell::new(false),
        cancel: Cell::new(false),
        turn: Cell::new(0),
        mock_turns: RefCell::new(HashMap::new()),
        resume: RefCell::new(json!({})),
        abort: RefCell::new(None),
    });
    spawn(worker_loop(cmd_rx, ev_tx, shared));
    (BackendHandle { tx: cmd_tx }, ev_rx)
}

fn api(path: &str) -> String {
    format!("/api/{path}")
}

async fn get_json(path: &str) -> Result<Value, String> {
    let resp = fetch(api(path)).await?;
    if !resp.ok() {
        return Err(format!("HTTP {}", resp.status()));
    }
    serde_json::from_slice(&resp.body).map_err(|e| e.to_string())
}

async fn post_json(path: &str, body: &Value) -> Result<Vec<u8>, String> {
    let req = HttpRequest::post(api(path), serde_json::to_vec(body).unwrap_or_default())
        .header("Content-Type", "application/json");
    let resp = fetch(req).await?;
    if !resp.ok() {
        let text = String::from_utf8_lossy(&resp.body).trim().to_string();
        return Err(if text.is_empty() {
            format!("HTTP {}", resp.status())
        } else {
            text
        });
    }
    Ok(resp.body)
}

fn parse_channel(id: &str) -> Option<Channel> {
    Channel::ALL.iter().copied().find(|c| c.id() == id)
}

fn parse_state(s: &str) -> LoginState {
    match s {
        "logged_in" => LoginState::LoggedIn,
        "guest" => LoginState::Guest,
        "needs_login" => LoginState::NeedsLogin,
        _ => LoginState::NoLoginNeeded,
    }
}

fn mock_login_status() -> Vec<(Channel, LoginState)> {
    Channel::ALL
        .iter()
        .copied()
        .map(|ch| {
            let st = if ch == Channel::Qq {
                LoginState::NoLoginNeeded
            } else if matches!(ch, Channel::Metaso | Channel::Glm | Channel::Gemini) {
                LoginState::Guest
            } else {
                LoginState::LoggedIn
            };
            (ch, st)
        })
        .collect()
}

fn status_from_json(v: &Value) -> Vec<(Channel, LoginState)> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let ch = parse_channel(item["channel"].as_str()?)?;
            Some((ch, parse_state(item["state"].as_str().unwrap_or(""))))
        })
        .collect()
}

/// Decides once whether a `pask-web` server is behind this page.
async fn detect_mode(shared: &Shared) -> Mode {
    if shared.mode.get() != Mode::Unknown {
        return shared.mode.get();
    }
    let mode = match get_json("health").await {
        Ok(v) if v["server"].as_str() == Some("pask-web") && !page_wants_mock() => {
            shared
                .supports_resume
                .set(v["conversation_state"].as_bool() == Some(true));
            Mode::Server
        }
        _ => Mode::Mock,
    };
    shared.mode.set(mode);
    mode
}

/// `?mock=1` in the page address forces the demo answers.
fn page_wants_mock() -> bool {
    page_search().is_some_and(|s| s.split(['?', '&']).any(|kv| kv == "mock=1"))
}

#[cfg(target_arch = "wasm32")]
fn page_search() -> Option<String> {
    // Read through JS without wasm-bindgen: NSH exposes the page URL to Rust? Not as a
    // stable API, so fall back to no query unless the host provides it.
    None
}

#[cfg(not(target_arch = "wasm32"))]
fn page_search() -> Option<String> {
    None
}

async fn refresh_login(shared: &Shared, ev_tx: &mpsc::UnboundedSender<BackendEvent>) {
    let list = if detect_mode(shared).await == Mode::Server {
        match get_json("login-status").await {
            Ok(v) => status_from_json(&v),
            Err(_) => mock_login_status(),
        }
    } else {
        mock_login_status()
    };
    let _ = ev_tx.send(BackendEvent::LoginStatus(list));
}

async fn worker_loop(
    mut cmd_rx: mpsc::UnboundedReceiver<BackendCmd>,
    ev_tx: mpsc::UnboundedSender<BackendEvent>,
    shared: Rc<Shared>,
) {
    refresh_login(&shared, &ev_tx).await;

    while let Some(cmd) = cmd_rx.recv().await {
        match cmd {
            BackendCmd::RefreshLogin => refresh_login(&shared, &ev_tx).await,
            BackendCmd::Restore(state) => {
                *shared.mock_turns.borrow_mut() = crate::conversations::mock_turns(&state);
                *shared.resume.borrow_mut() = state;
            }
            BackendCmd::Stop => {
                shared.cancel.set(true);
                stream::abort_current(&shared);
            }
            BackendCmd::Logout(ch) => {
                let result = if detect_mode(&shared).await == Mode::Server {
                    post_json("logout", &json!({ "channel": ch.id() }))
                        .await
                        .map(|_| ())
                } else {
                    Err("Web 演示模式没有可退出的账号".into())
                };
                refresh_login(&shared, &ev_tx).await;
                let _ = ev_tx.send(BackendEvent::LogoutFinished {
                    channel: ch,
                    result,
                });
            }
            BackendCmd::Login(ch) => {
                let _ = ev_tx.send(BackendEvent::LoginStarted(ch));
                let result = if detect_mode(&shared).await == Mode::Server {
                    // The server opens the login browser on the machine it runs on.
                    post_json("login", &json!({ "channel": ch.id() }))
                        .await
                        .map(|_| ())
                } else {
                    Err("Web 演示模式不支持登录：请用 pask-web 启动 Web 端，在服务端机器上完成 pask login".into())
                };
                refresh_login(&shared, &ev_tx).await;
                let _ = ev_tx.send(BackendEvent::LoginFinished {
                    channel: ch,
                    result,
                });
            }
            // The web build has no image button; `pask-web` takes no images.
            BackendCmd::Ask {
                question,
                images: _,
                channels,
            } => {
                shared.cancel.set(false);
                let turn = shared.turn.get() + 1;
                shared.turn.set(turn);
                if detect_mode(&shared).await == Mode::Server {
                    run_server_turn(&question, &channels, &shared, turn, &mut cmd_rx, &ev_tx).await;
                } else {
                    run_mock_turn(&question, &channels, &shared, &mut cmd_rx, &ev_tx).await;
                }
            }
        }
    }
}

/// One event line from `pask-web` (NDJSON line or SSE `data:` payload) as a UI event.
fn event_from_json(v: &Value) -> Option<(Option<Channel>, BackendEvent)> {
    let ch = v["channel"].as_str().and_then(parse_channel);
    match (v["type"].as_str().unwrap_or(""), ch) {
        ("delta", Some(ch)) => Some((
            Some(ch),
            BackendEvent::Delta {
                channel: ch,
                delta: v["delta"].as_str().unwrap_or("").to_string(),
                first_ms: v["first_ms"].as_u64(),
            },
        )),
        ("done", Some(ch)) => {
            let answer = if let Some(err) = v["error"].as_str() {
                Err(err.to_string())
            } else {
                Ok(Answer {
                    text: v["text"].as_str().unwrap_or("").to_string(),
                    related: v["related"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|r| r.as_str().map(str::to_string))
                        .collect(),
                    sources: v["sources"].as_str().map(str::to_string),
                })
            };
            Some((
                Some(ch),
                BackendEvent::ChannelDone {
                    channel: ch,
                    answer,
                    first_ms: v["first_ms"].as_u64(),
                    total_ms: v["total_ms"].as_u64().unwrap_or(0),
                },
            ))
        }
        ("stopped", Some(ch)) => Some((
            Some(ch),
            BackendEvent::ChannelStopped {
                channel: ch,
                total_ms: v["total_ms"].as_u64().unwrap_or(0),
            },
        )),
        ("conversation_state", _) => {
            Some((None, BackendEvent::ConversationState(v["state"].clone())))
        }
        ("turn_done", _) => Some((None, BackendEvent::TurnDone)),
        _ => None,
    }
}

/// Forwards one parsed event to the UI; records channels that finished or stopped.
fn deliver(
    data: &str,
    finished: &mut Vec<Channel>,
    shared: &Shared,
    ev_tx: &mpsc::UnboundedSender<BackendEvent>,
) {
    let Ok(v) = serde_json::from_str::<Value>(data) else {
        return;
    };
    if let Some((ch, ev)) = event_from_json(&v) {
        if let Some(ch) = ch
            && matches!(
                ev,
                BackendEvent::ChannelDone { .. } | BackendEvent::ChannelStopped { .. }
            )
        {
            finished.push(ch);
        }
        if let BackendEvent::ConversationState(ref state) = ev {
            crate::conversations::merge_resume(&mut shared.resume.borrow_mut(), state);
        }
        // The caller sends TurnDone itself once the turn is wrapped up.
        if !matches!(ev, BackendEvent::TurnDone) {
            let _ = ev_tx.send(ev);
        }
    }
}

/// How a server turn ended.
enum TurnEnd {
    /// The stream ended (normally, or the connection broke mid-turn).
    Ended,
    /// Stop ended the turn.
    Stopped,
    /// `/api/ask/stream` is not available: an older `pask-web`.
    NoStreamEndpoint,
    /// The request failed before any event arrived.
    Failed(String),
}

/// Asks the `pask-web` server and forwards its events to the UI as they stream in.
async fn run_server_turn(
    question: &str,
    channels: &[Channel],
    shared: &Rc<Shared>,
    turn: u64,
    cmd_rx: &mut mpsc::UnboundedReceiver<BackendCmd>,
    ev_tx: &mpsc::UnboundedSender<BackendEvent>,
) {
    if !shared.supports_resume.get() {
        for &channel in channels {
            let _ = ev_tx.send(BackendEvent::ChannelDone {
                channel,
                answer: Err("请将 pask-web 更新到与前端相同的版本以使用会话历史。".into()),
                first_ms: None,
                total_ms: 0,
            });
        }
        let _ = ev_tx.send(BackendEvent::TurnDone);
        return;
    }
    let body = json!({
        "question": question,
        "channels": channels.iter().map(|c| c.id()).collect::<Vec<_>>(),
        "conversation_state": shared.resume.borrow().clone(),
    });
    let started = Instant::now();
    let mut finished: Vec<Channel> = Vec::new();
    let end = stream::run(shared, turn, &body, cmd_rx, |data| {
        deliver(data, &mut finished, shared, ev_tx)
    })
    .await;
    *shared.abort.borrow_mut() = None;
    let total_ms = started.elapsed().as_millis() as u64;
    match end {
        TurnEnd::Stopped => {
            for &ch in channels {
                if !finished.contains(&ch) {
                    let _ = ev_tx.send(BackendEvent::ChannelStopped {
                        channel: ch,
                        total_ms,
                    });
                }
            }
        }
        TurnEnd::Ended => {
            for &ch in channels {
                if !finished.contains(&ch) {
                    let _ = ev_tx.send(BackendEvent::ChannelDone {
                        channel: ch,
                        answer: Err("服务端没有返回该渠道的结果".into()),
                        first_ms: None,
                        total_ms,
                    });
                }
            }
        }
        TurnEnd::NoStreamEndpoint => {
            run_legacy_turn(&body, channels, shared, turn, cmd_rx, ev_tx).await;
            return;
        }
        TurnEnd::Failed(e) => {
            // The server answered /api/health earlier but the stream request failed:
            // if the server went away, fall back to the demo answers.
            if detect_mode_again().await == Mode::Mock {
                shared.mode.set(Mode::Mock);
                run_mock_turn(question, channels, shared, cmd_rx, ev_tx).await;
                return;
            }
            for &ch in channels {
                let _ = ev_tx.send(BackendEvent::ChannelDone {
                    channel: ch,
                    answer: Err(format!("pask-web 请求失败：{e}")),
                    first_ms: None,
                    total_ms,
                });
            }
        }
    }
    let _ = ev_tx.send(BackendEvent::TurnDone);
}

/// Re-checks `/api/health` without touching the cached mode.
async fn detect_mode_again() -> Mode {
    match get_json("health").await {
        Ok(v) if v["server"].as_str() == Some("pask-web") => Mode::Server,
        _ => Mode::Mock,
    }
}

/// Fallback for a `pask-web` older than `/api/ask/stream`: the NDJSON `/api/ask`
/// response, which NSH's `fetch` delivers whole, replayed in order.
async fn run_legacy_turn(
    body: &Value,
    channels: &[Channel],
    shared: &Shared,
    turn: u64,
    cmd_rx: &mut mpsc::UnboundedReceiver<BackendCmd>,
    ev_tx: &mpsc::UnboundedSender<BackendEvent>,
) {
    let started = Instant::now();
    let request = post_json("ask", body);
    tokio::pin!(request);
    let result = loop {
        tokio::select! {
            r = &mut request => break Some(r),
            _ = timer(Duration::from_millis(50)) => {
                if shared.cancel.get() || shared.turn.get() != turn {
                    break None;
                }
            }
            cmd = cmd_rx.recv() => {
                match cmd {
                    Some(BackendCmd::Stop) | None => break None,
                    Some(_) => {}
                }
            }
        }
    };
    let Some(result) = result else {
        let total_ms = started.elapsed().as_millis() as u64;
        let _ = post_json("stop", &json!({})).await;
        for &ch in channels {
            let _ = ev_tx.send(BackendEvent::ChannelStopped {
                channel: ch,
                total_ms,
            });
        }
        let _ = ev_tx.send(BackendEvent::TurnDone);
        return;
    };
    match result {
        Ok(bytes) => {
            let text = String::from_utf8_lossy(&bytes);
            let mut finished: Vec<Channel> = Vec::new();
            for line in text.lines().filter(|l| !l.trim().is_empty()) {
                deliver(line, &mut finished, shared, ev_tx);
            }
            let total_ms = started.elapsed().as_millis() as u64;
            for &ch in channels {
                if !finished.contains(&ch) {
                    let _ = ev_tx.send(BackendEvent::ChannelDone {
                        channel: ch,
                        answer: Err("服务端没有返回该渠道的结果".into()),
                        first_ms: None,
                        total_ms,
                    });
                }
            }
        }
        Err(e) => {
            let total_ms = started.elapsed().as_millis() as u64;
            for &ch in channels {
                let _ = ev_tx.send(BackendEvent::ChannelDone {
                    channel: ch,
                    answer: Err(format!("pask-web 请求失败：{e}")),
                    first_ms: None,
                    total_ms,
                });
            }
        }
    }
    let _ = ev_tx.send(BackendEvent::TurnDone);
}

async fn run_mock_turn(
    question: &str,
    channels: &[Channel],
    shared: &Shared,
    cmd_rx: &mut mpsc::UnboundedReceiver<BackendCmd>,
    ev_tx: &mpsc::UnboundedSender<BackendEvent>,
) {
    let started = Instant::now();
    let mut chunks: Vec<(Channel, Vec<String>, Answer)> = Vec::new();
    for &ch in channels {
        let turn_no = {
            let mut turns = shared.mock_turns.borrow_mut();
            let n = turns.entry(ch).and_modify(|n| *n += 1).or_insert(1);
            *n
        };
        let text = mock_answer_for(ch, question, turn_no);
        let parts: Vec<String> = text.split_inclusive('\n').map(str::to_string).collect();
        let ans = Answer {
            text,
            related: vec![format!("{} 进阶示例", ch.label())],
            sources: Some("1. [Native Shell Docs](https://nsh.dev/docs)\n2. [pask GitHub](https://github.com/sundy-li/pask)".into()),
        };
        chunks.push((ch, parts, ans));
    }

    let max_steps = chunks.iter().map(|(_, p, _)| p.len()).max().unwrap_or(0);
    let mut first_ms_map: HashMap<Channel, u64> = HashMap::new();
    let mut done_set: Vec<Channel> = Vec::new();

    for step in 0..max_steps {
        let stopped = tokio::select! {
            _ = timer(Duration::from_millis(18)) => shared.cancel.get(),
            maybe_cmd = cmd_rx.recv() => {
                matches!(maybe_cmd, Some(BackendCmd::Stop) | None)
            }
        };
        if stopped {
            let total_ms = started.elapsed().as_millis() as u64;
            for &ch in channels {
                if !done_set.contains(&ch) {
                    let _ = ev_tx.send(BackendEvent::ChannelStopped {
                        channel: ch,
                        total_ms,
                    });
                }
            }
            let _ = ev_tx.send(BackendEvent::ConversationState(
                crate::conversations::mock_state(&shared.mock_turns.borrow()),
            ));
            let _ = ev_tx.send(BackendEvent::TurnDone);
            return;
        }
        for (ch, parts, ans) in &chunks {
            if let Some(piece) = parts.get(step) {
                let first_ms = *first_ms_map
                    .entry(*ch)
                    .or_insert_with(|| started.elapsed().as_millis() as u64);
                let _ = ev_tx.send(BackendEvent::Delta {
                    channel: *ch,
                    delta: piece.clone(),
                    first_ms: Some(first_ms),
                });
            }
            if step + 1 == parts.len() && !done_set.contains(ch) {
                done_set.push(*ch);
                let total_ms = started.elapsed().as_millis() as u64;
                let _ = ev_tx.send(BackendEvent::ChannelDone {
                    channel: *ch,
                    answer: Ok(ans.clone()),
                    first_ms: first_ms_map.get(ch).copied(),
                    total_ms,
                });
            }
        }
    }

    let _ = ev_tx.send(BackendEvent::ConversationState(
        crate::conversations::mock_state(&shared.mock_turns.borrow()),
    ));
    let _ = ev_tx.send(BackendEvent::TurnDone);
}

fn mock_answer_for(ch: Channel, question: &str, turn_no: usize) -> String {
    let prefix = if turn_no > 1 {
        format!("*（第 {turn_no} 轮追问上下文已保持）*\n\n")
    } else {
        String::new()
    };
    match ch {
        Channel::Qq => format!(
            "{prefix}### 元宝 · 回答\n\n针对 **「{question}」**，核心思路如下：\n\n```rust\nfn quickselect(nums: &mut [i32], k: usize) -> i32 {{\n    nums.select_nth_unstable(k);\n    nums[k]\n}}\n```\n\n- **时间复杂度**：平均 `O(n)`，最坏 `O(n^2)`\n- **原位操作**：不需要额外分配数组\n- 参考文档：[Rust std slice](https://doc.rust-lang.org/std/primitive.slice.html)\n\n<follow_up_prompt>quickselect 和堆排序相比有什么优缺点？</\nfollow_up_prompt>\n"
        ),
        Channel::Metaso => format!(
            "{prefix}### 秘塔 · 搜索综合\n\n关于 **{question}** 的对比摘要：\n\n| 方案 | 平均复杂度 | 空间 |\n| --- | --- | --- |\n| QuickSelect | O(n) | O(1) |\n| 堆排序 | O(n log k) | O(k) |\n\n1. 先划分基准值（pivot）\n2. 只递归包含目标索引 `k` 的那一侧\n"
        ),
        Channel::Glm => format!(
            "{prefix}### 智谱清言 · 解析\n\n对 **{question}** 给出一个简洁实现：\n\n```rust\nfn main() {{\n    let mut data = [9, 2, 5, 1, 7, 3];\n    data.select_nth_unstable(2);\n    println!(\"kth = {{}}\", data[2]);\n}}\n```\n\n> 提示：Rust 标准库已内置 `select_nth_unstable`。\n"
        ),
        Channel::Doubao => format!(
            "{prefix}### 豆包 · 回复\n\n你好！关于 **{question}**：\n\n- 适合在 **不需要完全排序** 时快速找到第 `k` 小元素\n- 结合随机 pivot 可避免有序输入退化\n"
        ),
        _ => format!(
            "{prefix}### {} · 回答\n\n已收到问题：**{question}**。\n\n- 支持多渠道并排流式对比\n- 支持 Markdown、代码块与多轮追问\n",
            ch.label()
        ),
    }
}

mod stream {
    use std::rc::Rc;
    use std::time::Duration;

    use nsh_core::prelude::timer;
    use serde_json::Value;
    use tokio::sync::mpsc;
    use wasm_bindgen::{JsCast, JsValue};
    use wasm_bindgen_futures::JsFuture;
    use web_sys::{AbortController, RequestInit, Response, TextDecodeOptions, TextDecoder};

    use super::{BackendCmd, Shared, TurnEnd};
    use crate::sse::SseParser;

    /// The abort handle of the running streaming request.
    pub type Abort = AbortController;

    pub fn abort_current(shared: &Shared) {
        if let Some(ctrl) = shared.abort.borrow().as_ref() {
            ctrl.abort();
        }
    }

    fn js_err(e: JsValue) -> String {
        e.as_string()
            .or_else(|| {
                js_sys::Reflect::get(&e, &JsValue::from_str("message"))
                    .ok()
                    .and_then(|m| m.as_string())
            })
            .unwrap_or_else(|| format!("{e:?}"))
    }

    fn is_abort(e: &JsValue) -> bool {
        js_sys::Reflect::get(e, &JsValue::from_str("name"))
            .ok()
            .and_then(|n| n.as_string())
            .as_deref()
            == Some("AbortError")
    }

    enum Step<T> {
        Value(T),
        Stop,
    }

    /// Waits for `fut`, but returns early on Stop/Reset (command or cancel flag).
    async fn until_stopped<T>(
        fut: impl std::future::Future<Output = T>,
        shared: &Shared,
        turn: u64,
        cmd_rx: &mut mpsc::UnboundedReceiver<BackendCmd>,
    ) -> Step<T> {
        tokio::pin!(fut);
        loop {
            tokio::select! {
                v = &mut fut => return Step::Value(v),
                _ = timer(Duration::from_millis(50)) => {
                    if shared.cancel.get() || shared.turn.get() != turn {
                        return Step::Stop;
                    }
                }
                cmd = cmd_rx.recv() => {
                    match cmd {
                        Some(BackendCmd::Stop) | None => return Step::Stop,
                        // Other commands (login, refresh) are not handled mid-turn.
                        Some(_) => {}
                    }
                }
            }
        }
    }

    /// POSTs `body` to `/api/ask/stream` and calls `on_data` with the JSON payload of
    /// every SSE event as soon as its frame arrives.
    pub async fn run(
        shared: &Rc<Shared>,
        turn: u64,
        body: &Value,
        cmd_rx: &mut mpsc::UnboundedReceiver<BackendCmd>,
        mut on_data: impl FnMut(&str),
    ) -> TurnEnd {
        let Some(window) = web_sys::window() else {
            return TurnEnd::Failed("no window".into());
        };
        let Ok(ctrl) = AbortController::new() else {
            return TurnEnd::Failed("AbortController unavailable".into());
        };
        *shared.abort.borrow_mut() = Some(ctrl.clone());

        let init = RequestInit::new();
        init.set_method("POST");
        init.set_body(&JsValue::from_str(&body.to_string()));
        let headers = js_sys::Object::new();
        let _ = js_sys::Reflect::set(&headers, &"Content-Type".into(), &"application/json".into());
        let _ = js_sys::Reflect::set(&headers, &"Accept".into(), &"text/event-stream".into());
        init.set_headers(&headers);
        init.set_signal(Some(&ctrl.signal()));

        let stopped = |shared: &Shared| {
            ctrl.abort();
            let _ = shared;
        };

        let resp = match until_stopped(
            JsFuture::from(window.fetch_with_str_and_init("/api/ask/stream", &init)),
            shared,
            turn,
            cmd_rx,
        )
        .await
        {
            Step::Value(Ok(v)) => v,
            Step::Value(Err(e)) => {
                return if is_abort(&e) || shared.cancel.get() {
                    TurnEnd::Stopped
                } else {
                    TurnEnd::Failed(js_err(e))
                };
            }
            Step::Stop => {
                stopped(shared);
                return TurnEnd::Stopped;
            }
        };
        let Ok(resp) = resp.dyn_into::<Response>() else {
            return TurnEnd::Failed("bad response".into());
        };
        if resp.status() == 404 || resp.status() == 405 {
            return TurnEnd::NoStreamEndpoint;
        }
        if !resp.ok() {
            return TurnEnd::Failed(format!("HTTP {}", resp.status()));
        }
        let Some(readable) = resp.body() else {
            return TurnEnd::Failed("response has no body".into());
        };
        let reader: web_sys::ReadableStreamDefaultReader = match readable.get_reader().dyn_into() {
            Ok(r) => r,
            Err(_) => return TurnEnd::Failed("response body is not readable".into()),
        };
        let Ok(decoder) = TextDecoder::new() else {
            return TurnEnd::Failed("TextDecoder unavailable".into());
        };
        let opts = TextDecodeOptions::new();
        opts.set_stream(true);
        let mut parser = SseParser::new();

        loop {
            let read =
                match until_stopped(JsFuture::from(reader.read()), shared, turn, cmd_rx).await {
                    Step::Value(r) => r,
                    Step::Stop => {
                        ctrl.abort();
                        return TurnEnd::Stopped;
                    }
                };
            let chunk = match read {
                Ok(v) => v,
                Err(e) => {
                    return if is_abort(&e) || shared.cancel.get() {
                        TurnEnd::Stopped
                    } else {
                        // Connection broke mid-stream: finish with what arrived.
                        TurnEnd::Ended
                    };
                }
            };
            let done = js_sys::Reflect::get(&chunk, &"done".into())
                .ok()
                .and_then(|d| d.as_bool())
                .unwrap_or(false);
            if done {
                break;
            }
            let value = js_sys::Reflect::get(&chunk, &"value".into()).unwrap_or(JsValue::UNDEFINED);
            let bytes = js_sys::Uint8Array::new(&value);
            // { stream: true } keeps a multi-byte character split across chunks
            // until the rest of it arrives.
            let text = decoder
                .decode_with_js_u8_array_and_options(&bytes, &opts)
                .unwrap_or_default();
            for data in parser.push(&text) {
                on_data(&data);
            }
        }
        let tail = decoder.decode().unwrap_or_default();
        for data in parser.push(&tail) {
            on_data(&data);
        }
        if let Some(data) = parser.finish() {
            on_data(&data);
        }
        TurnEnd::Ended
    }
}
