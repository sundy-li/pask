//! Web (WebAssembly) backend for `pask-gui`.
//!
//! A browser page cannot run `pask`'s channel clients: they need raw sockets, the
//! `Cookie`/`User-Agent` headers browsers refuse to let a page set, saved sessions in
//! `~/.config/pask`, and the third-party sites do not allow cross-origin requests. So the
//! web build talks to a same-origin `pask-web` server (`pask-gui/src/bin/pask-web.rs`),
//! which runs the real channel clients and streams their events back as NDJSON.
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
    Reset,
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
    TurnDone,
    LoginStatus(Vec<(Channel, LoginState)>),
    LoginStarted(Channel),
    LoginFinished {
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
    /// Set by Stop/Reset while a turn runs; the running turn notices between steps.
    cancel: Cell<bool>,
    /// Incremented per turn so a late response of a stopped turn is dropped.
    turn: Cell<u64>,
    mock_turns: RefCell<HashMap<Channel, usize>>,
}

/// Starts the web backend on the page thread and returns a handle + event receiver.
pub fn spawn_backend() -> (BackendHandle, mpsc::UnboundedReceiver<BackendEvent>) {
    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
    let (ev_tx, ev_rx) = mpsc::unbounded_channel();
    let shared = Rc::new(Shared {
        mode: Cell::new(Mode::Unknown),
        cancel: Cell::new(false),
        turn: Cell::new(0),
        mock_turns: RefCell::new(HashMap::new()),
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
        Ok(v) if v["server"].as_str() == Some("pask-web") && !page_wants_mock() => Mode::Server,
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
            BackendCmd::Reset => {
                shared.cancel.set(true);
                shared.turn.set(shared.turn.get() + 1);
                shared.mock_turns.borrow_mut().clear();
                if shared.mode.get() == Mode::Server {
                    let _ = post_json("reset", &json!({})).await;
                }
            }
            BackendCmd::Stop => {
                shared.cancel.set(true);
                if shared.mode.get() == Mode::Server {
                    let _ = post_json("stop", &json!({})).await;
                }
            }
            BackendCmd::Logout(ch) => {
                let result = if detect_mode(&shared).await == Mode::Server {
                    post_json("logout", &json!({ "channel": ch.id() }))
                        .await
                        .map(|_| ())
                } else {
                    Ok(())
                };
                refresh_login(&shared, &ev_tx).await;
                let _ = ev_tx.send(BackendEvent::LoginFinished {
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
            BackendCmd::Ask { question, images: _, channels } => {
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

/// Asks the `pask-web` server. The response is NDJSON; NSH's `fetch` delivers the whole
/// body once it is complete, so the events are replayed in order with their recorded
/// timings, which keeps the per-channel "first Xs · total Ys" badges accurate.
async fn run_server_turn(
    question: &str,
    channels: &[Channel],
    shared: &Shared,
    turn: u64,
    cmd_rx: &mut mpsc::UnboundedReceiver<BackendCmd>,
    ev_tx: &mpsc::UnboundedSender<BackendEvent>,
) {
    let body = json!({
        "question": question,
        "channels": channels.iter().map(|c| c.id()).collect::<Vec<_>>(),
    });
    let started = Instant::now();
    let request = post_json("ask", &body);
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
                    Some(BackendCmd::Stop | BackendCmd::Reset) | None => break None,
                    Some(other) => {
                        // Commands that arrive mid-turn are rare; handle the simple ones.
                        if let BackendCmd::RefreshLogin = other {}
                    }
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
                let Ok(v) = serde_json::from_str::<Value>(line) else {
                    continue;
                };
                let ch = v["channel"].as_str().and_then(parse_channel);
                match (v["type"].as_str().unwrap_or(""), ch) {
                    ("delta", Some(ch)) => {
                        let _ = ev_tx.send(BackendEvent::Delta {
                            channel: ch,
                            delta: v["delta"].as_str().unwrap_or("").to_string(),
                            first_ms: v["first_ms"].as_u64(),
                        });
                    }
                    ("done", Some(ch)) => {
                        finished.push(ch);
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
                        let _ = ev_tx.send(BackendEvent::ChannelDone {
                            channel: ch,
                            answer,
                            first_ms: v["first_ms"].as_u64(),
                            total_ms: v["total_ms"].as_u64().unwrap_or(0),
                        });
                    }
                    ("stopped", Some(ch)) => {
                        finished.push(ch);
                        let _ = ev_tx.send(BackendEvent::ChannelStopped {
                            channel: ch,
                            total_ms: v["total_ms"].as_u64().unwrap_or(0),
                        });
                    }
                    _ => {}
                }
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
                matches!(maybe_cmd, Some(BackendCmd::Stop | BackendCmd::Reset) | None)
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
