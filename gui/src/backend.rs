//! Background tokio worker that drives `pask_cli` channels and streams
//! deltas/results back to the NSH UI thread.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use pask_cli::{
    Answer, Channel, Clients, Image, LoginState, channel_login_status, config, connect_channel,
    login,
};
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
    Restore(serde_json::Value),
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
    ConversationState(serde_json::Value),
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

/// Spawns the background tokio runtime thread and returns a handle + event receiver.
pub fn spawn_backend() -> (BackendHandle, mpsc::UnboundedReceiver<BackendEvent>) {
    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
    let (ev_tx, ev_rx) = mpsc::unbounded_channel();

    let mock_mode = std::env::var("PASK_GUI_MOCK").ok().as_deref() == Some("1");

    std::thread::Builder::new()
        .name("pask-gui-backend".into())
        .spawn(move || {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .expect("build tokio runtime for pask-gui");
            rt.block_on(worker_loop(cmd_rx, ev_tx, mock_mode));
        })
        .expect("spawn pask-gui-backend thread");

    (BackendHandle { tx: cmd_tx }, ev_rx)
}

fn load_config_and_kagi() -> (config::Config, Option<PathBuf>, Option<String>) {
    let (cfg, cfg_path) = config::load(None).unwrap_or_else(|_| (config::Config::default(), None));
    let kagi_login = config::load_session(Channel::Kagi)
        .ok()
        .flatten()
        .and_then(|s| s.cookie_value("kagi_session"));
    let legacy = config::legacy_kagi_session().ok().flatten();
    let kagi_session = config::kagi_session(
        std::env::var("PASK_KAGI_SESSION").ok(),
        kagi_login,
        &cfg,
        legacy,
    );
    (cfg, cfg_path, kagi_session)
}

fn collect_login_status(cfg: &config::Config, mock_mode: bool) -> Vec<(Channel, LoginState)> {
    Channel::ALL
        .iter()
        .copied()
        .map(|ch| {
            if mock_mode {
                let st = if ch == Channel::Qq {
                    LoginState::NoLoginNeeded
                } else if matches!(ch, Channel::Metaso | Channel::Glm | Channel::Gemini) {
                    LoginState::Guest
                } else {
                    LoginState::LoggedIn
                };
                (ch, st)
            } else {
                (ch, channel_login_status(ch, cfg))
            }
        })
        .collect()
}

async fn worker_loop(
    mut cmd_rx: mpsc::UnboundedReceiver<BackendCmd>,
    ev_tx: mpsc::UnboundedSender<BackendEvent>,
    mock_mode: bool,
) {
    let (mut cfg, _, _) = load_config_and_kagi();
    let _ = ev_tx.send(BackendEvent::LoginStatus(collect_login_status(
        &cfg, mock_mode,
    )));

    let mut clients = Clients::default();
    let mut mock_turns: HashMap<Channel, usize> = HashMap::new();
    let mut resume = serde_json::json!({});

    while let Some(cmd) = cmd_rx.recv().await {
        match cmd {
            BackendCmd::RefreshLogin => {
                let (fresh, _, _) = load_config_and_kagi();
                if cfg.metaso.cookie != fresh.metaso.cookie {
                    clients.disconnect(Channel::Metaso);
                }
                cfg = fresh;
                let _ = ev_tx.send(BackendEvent::LoginStatus(collect_login_status(
                    &cfg, mock_mode,
                )));
            }
            BackendCmd::Restore(state) => {
                clients = Clients::default();
                mock_turns = crate::conversations::mock_turns(&state);
                resume = state;
            }
            BackendCmd::Logout(ch) => {
                let res = if mock_mode {
                    Ok(())
                } else {
                    login::logout(ch).map_err(|e| format!("{e:#}"))
                };
                clients.disconnect(ch);
                (cfg, _, _) = load_config_and_kagi();
                let _ = ev_tx.send(BackendEvent::LoginStatus(collect_login_status(
                    &cfg, mock_mode,
                )));
                let _ = ev_tx.send(BackendEvent::LogoutFinished {
                    channel: ch,
                    result: res,
                });
            }
            BackendCmd::Login(ch) => {
                let _ = ev_tx.send(BackendEvent::LoginStarted(ch));
                let res = if mock_mode {
                    tokio::time::sleep(Duration::from_millis(120)).await;
                    Ok(())
                } else {
                    login::login(ch, None, cfg.browser.path.as_deref())
                        .await
                        .map_err(|e| format!("{e:#}"))
                };
                clients.disconnect(ch);
                (cfg, _, _) = load_config_and_kagi();
                let _ = ev_tx.send(BackendEvent::LoginStatus(collect_login_status(
                    &cfg, mock_mode,
                )));
                let _ = ev_tx.send(BackendEvent::LoginFinished {
                    channel: ch,
                    result: res,
                });
            }
            BackendCmd::Stop => {}
            BackendCmd::Ask {
                question,
                images,
                channels,
            } => {
                if mock_mode {
                    run_mock_turn(
                        &question,
                        images.len(),
                        &channels,
                        &mut mock_turns,
                        &mut cmd_rx,
                        &ev_tx,
                    )
                    .await;
                    continue;
                }

                let (fresh_cfg, cfg_path, kagi_session) = load_config_and_kagi();
                cfg = fresh_cfg;
                let _ = ev_tx.send(BackendEvent::LoginStatus(collect_login_status(&cfg, false)));

                for &ch in &channels {
                    if !clients.is_connected(ch) {
                        let r = connect_channel(
                            &mut clients,
                            ch,
                            crate::conversations::channel_resume(&resume, ch),
                            &cfg,
                            cfg_path.as_deref(),
                            kagi_session.as_deref(),
                        )
                        .await;
                        if let Err(e) = r {
                            clients.failed.push((ch, format!("{e:#}")));
                        }
                    }
                }

                let started = Instant::now();
                let first_seen = std::sync::Mutex::new(HashMap::<Channel, u64>::new());
                let ev_tx_delta = ev_tx.clone();
                let on_delta = |ch: Channel, d: &str| {
                    let mut guard = first_seen.lock().unwrap();
                    let first_ms = *guard
                        .entry(ch)
                        .or_insert_with(|| started.elapsed().as_millis() as u64);
                    let _ = ev_tx_delta.send(BackendEvent::Delta {
                        channel: ch,
                        delta: d.to_string(),
                        first_ms: Some(first_ms),
                    });
                };

                let mut remaining: Vec<Channel> = channels.clone();
                let mut tasks = clients.ask_selected(&question, &images, &on_delta, &channels);
                let mut stopped = false;

                loop {
                    tokio::select! {
                        next = tasks.next() => match next {
                            Some((ch, res)) => {
                                remaining.retain(|&c| c != ch);
                                let first_ms = first_seen.lock().unwrap().get(&ch).copied();
                                let total_ms = started.elapsed().as_millis() as u64;
                                let _ = ev_tx.send(BackendEvent::ChannelDone {
                                    channel: ch,
                                    answer: res.map_err(|e| format!("{e:#}")),
                                    first_ms,
                                    total_ms,
                                });
                            }
                            None => break,
                        },
                        maybe_cmd = cmd_rx.recv() => match maybe_cmd {
                            Some(BackendCmd::Stop) | None => {
                                stopped = true;
                                break;
                            }
                            _ => {}
                        }
                    }
                }
                drop(tasks);

                if stopped {
                    let total_ms = started.elapsed().as_millis() as u64;
                    for ch in remaining {
                        let _ = ev_tx.send(BackendEvent::ChannelStopped {
                            channel: ch,
                            total_ms,
                        });
                    }
                }
                let state = clients.state();
                crate::conversations::merge_resume(&mut resume, &state);
                let _ = ev_tx.send(BackendEvent::ConversationState(state));
                let _ = ev_tx.send(BackendEvent::TurnDone);
            }
        }
    }
}

async fn run_mock_turn(
    question: &str,
    images: usize,
    channels: &[Channel],
    turns: &mut HashMap<Channel, usize>,
    cmd_rx: &mut mpsc::UnboundedReceiver<BackendCmd>,
    ev_tx: &mpsc::UnboundedSender<BackendEvent>,
) {
    let started = Instant::now();
    let mut chunks: Vec<(Channel, Vec<String>, Answer)> = Vec::new();
    for &ch in channels {
        let turn_no = turns.entry(ch).and_modify(|n| *n += 1).or_insert(1);
        let mut text = mock_answer_for(ch, question, *turn_no);
        if images > 0 {
            text.insert_str(0, &format!("收到 {images} 张图片。\n\n"));
        }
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
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_millis(18)) => {}
            maybe_cmd = cmd_rx.recv() => {
                if matches!(maybe_cmd, Some(BackendCmd::Stop) | None) {
                    let total_ms = started.elapsed().as_millis() as u64;
                    for &ch in channels {
                        if !done_set.contains(&ch) {
                            let _ = ev_tx.send(BackendEvent::ChannelStopped { channel: ch, total_ms });
                        }
                    }
                    let _ = ev_tx.send(BackendEvent::ConversationState(crate::conversations::mock_state(turns)));
                    let _ = ev_tx.send(BackendEvent::TurnDone);
                    return;
                }
            }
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
        crate::conversations::mock_state(turns),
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
