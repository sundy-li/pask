//! pask-web: serves the NSH web build of pask-gui and runs the real pask
//! channels for it.
//!
//! The browser build cannot call the AI sites itself (no raw sockets, browsers drop
//! Cookie/User-Agent headers a page tries to set, and the sites do not allow
//! cross-origin requests), so the page calls this same-origin API and the server uses
//! the saved logins in ~/.config/pask, exactly like the desktop GUI.
//!
//! GET  /api/health        {"server":"pask-web","mock":false}
//! GET  /api/login-status  [{"channel":"qq","state":"none"}, ...]
//! POST /api/ask           {"question":"...","channels":["qq","metaso"]} -> NDJSON events,
//!                         sent once the whole turn has finished
//! POST /api/ask/stream    same request -> text/event-stream (SSE); each event is one
//!                         `data:` line with the same JSON object as the NDJSON lines,
//!                         written as soon as the channel produces it
//! POST /api/stop          stops the running turn
//! POST /api/reset         starts a new conversation on every channel
//! POST /api/login         {"channel":"kimi"} opens the login browser on this machine
//! POST /api/logout        {"channel":"kimi"}
//!
//! Usage: pask-web [--dir <web build>] [--port 8787] [--host 127.0.0.1] [--mock]

use std::collections::HashMap;
use std::convert::Infallible;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use bytes::Bytes;
use futures_util::StreamExt;
use http_body_util::{BodyExt, Full, StreamBody};
use hyper::body::{Frame, Incoming};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use pask_cli::{
    Answer, Channel, Clients, LoginState, channel_login_status, config, connect_channel, login,
};
use pask_gui::sse;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::{Mutex, mpsc};

type Body = http_body_util::combinators::BoxBody<Bytes, Infallible>;

struct App {
    dir: PathBuf,
    mock: bool,
    state: Mutex<Conv>,
    cancel: AtomicBool,
}

struct Conv {
    clients: Clients,
}

fn main() {
    let mut dir = PathBuf::from(".nsh/out/Pask");
    let mut port: u16 = 8787;
    let mut host = "127.0.0.1".to_string();
    let mut mock = std::env::var("PASK_GUI_MOCK").ok().as_deref() == Some("1");
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--dir" => dir = PathBuf::from(args.next().unwrap_or_default()),
            "--port" => port = args.next().and_then(|p| p.parse().ok()).unwrap_or(port),
            "--host" => host = args.next().unwrap_or(host),
            "--mock" => mock = true,
            "-h" | "--help" => {
                println!(
                    "Usage: pask-web [--dir <web build>] [--port 8787] [--host 127.0.0.1] [--mock]"
                );
                return;
            }
            other => {
                eprintln!("pask-web: unknown argument {other}");
                std::process::exit(2);
            }
        }
    }
    if !dir.join("index.html").is_file() {
        eprintln!(
            "pask-web: {} has no index.html; build it first with nsh package --target web in gui (or pass --dir)",
            dir.display()
        );
        std::process::exit(1);
    }
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    rt.block_on(serve(dir, host, port, mock));
}

async fn serve(dir: PathBuf, host: String, port: u16, mock: bool) {
    let addr: SocketAddr = format!("{host}:{port}").parse().unwrap_or_else(|_| {
        eprintln!("pask-web: bad address {host}:{port}");
        std::process::exit(2);
    });
    let listener = TcpListener::bind(addr).await.unwrap_or_else(|e| {
        eprintln!("pask-web: cannot listen on {addr}: {e}");
        std::process::exit(1);
    });
    println!(
        "pask-web: serving {} at http://{addr}/{}",
        dir.display(),
        if mock { " (mock answers)" } else { "" }
    );
    let app = Arc::new(App {
        dir,
        mock,
        state: Mutex::new(Conv {
            clients: Clients::default(),
        }),
        cancel: AtomicBool::new(false),
    });
    let local = tokio::task::LocalSet::new();
    local
        .run_until(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    continue;
                };
                let app = app.clone();
                tokio::task::spawn_local(async move {
                    let io = TokioIo::new(stream);
                    let svc = service_fn(move |req| handle(app.clone(), req));
                    let _ = http1::Builder::new().serve_connection(io, svc).await;
                });
            }
        })
        .await;
}

fn full(status: StatusCode, ctype: &str, body: impl Into<Bytes>) -> Response<Body> {
    Response::builder()
        .status(status)
        .header("Content-Type", ctype)
        .header("Cache-Control", "no-cache")
        .body(Full::new(body.into()).boxed())
        .unwrap()
}

fn json_response(status: StatusCode, v: Value) -> Response<Body> {
    full(status, "application/json; charset=utf-8", v.to_string())
}

async fn handle(app: Arc<App>, req: Request<Incoming>) -> Result<Response<Body>, Infallible> {
    let path = req.uri().path().to_string();
    let method = req.method().clone();
    if let Some(api) = path.strip_prefix("/api/") {
        return Ok(handle_api(app, method, api, req).await);
    }
    if method != Method::GET && method != Method::HEAD {
        return Ok(full(
            StatusCode::METHOD_NOT_ALLOWED,
            "text/plain",
            "method not allowed",
        ));
    }
    Ok(serve_static(&app.dir, &path, req.headers()))
}

async fn read_json(req: Request<Incoming>) -> Value {
    let bytes = req
        .into_body()
        .collect()
        .await
        .map(|b| b.to_bytes())
        .unwrap_or_default();
    serde_json::from_slice(&bytes).unwrap_or(Value::Null)
}

fn channel_arg(v: &Value) -> Option<Channel> {
    let id = v["channel"].as_str()?;
    Channel::ALL.iter().copied().find(|c| c.id() == id)
}

fn state_id(s: LoginState) -> &'static str {
    match s {
        LoginState::NoLoginNeeded => "none",
        LoginState::LoggedIn => "logged_in",
        LoginState::Guest => "guest",
        LoginState::NeedsLogin => "needs_login",
    }
}

fn login_status(mock: bool) -> Value {
    let (cfg, _) = config::load(None).unwrap_or_else(|_| (config::Config::default(), None));
    Value::Array(
        Channel::ALL
            .iter()
            .copied()
            .map(|ch| {
                let st = if mock {
                    if ch == Channel::Qq {
                        LoginState::NoLoginNeeded
                    } else if matches!(ch, Channel::Metaso | Channel::Glm | Channel::Gemini) {
                        LoginState::Guest
                    } else {
                        LoginState::LoggedIn
                    }
                } else {
                    channel_login_status(ch, &cfg)
                };
                json!({ "channel": ch.id(), "state": state_id(st) })
            })
            .collect(),
    )
}

async fn handle_api(
    app: Arc<App>,
    method: Method,
    api: &str,
    req: Request<Incoming>,
) -> Response<Body> {
    match (method, api) {
        (Method::GET, "health") => json_response(
            StatusCode::OK,
            json!({ "server": "pask-web", "mock": app.mock, "conversation_state": true }),
        ),
        (Method::GET, "login-status") => json_response(StatusCode::OK, login_status(app.mock)),
        (Method::POST, "ask") => {
            let body = read_json(req).await;
            ask(app, body).await
        }
        (Method::POST, "ask/stream") => {
            let body = read_json(req).await;
            ask_stream(app, body)
        }
        (Method::POST, "stop") => {
            app.cancel.store(true, Ordering::SeqCst);
            json_response(StatusCode::OK, json!({ "ok": true }))
        }
        (Method::POST, "reset") => {
            app.cancel.store(true, Ordering::SeqCst);
            let mut conv = app.state.lock().await;
            conv.clients.reset();
            json_response(StatusCode::OK, json!({ "ok": true }))
        }
        (Method::POST, "logout") => {
            let body = read_json(req).await;
            let Some(ch) = channel_arg(&body) else {
                return json_response(
                    StatusCode::BAD_REQUEST,
                    json!({ "error": "unknown channel" }),
                );
            };
            let res = if app.mock {
                Ok(())
            } else {
                login::logout(ch).map_err(|e| format!("{e:#}"))
            };
            app.state.lock().await.clients.disconnect(ch);
            match res {
                Ok(()) => json_response(StatusCode::OK, json!({ "ok": true })),
                Err(e) => full(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "text/plain; charset=utf-8",
                    e,
                ),
            }
        }
        (Method::POST, "login") => {
            let body = read_json(req).await;
            let Some(ch) = channel_arg(&body) else {
                return json_response(
                    StatusCode::BAD_REQUEST,
                    json!({ "error": "unknown channel" }),
                );
            };
            let res = if app.mock {
                Ok(())
            } else {
                let (cfg, _) =
                    config::load(None).unwrap_or_else(|_| (config::Config::default(), None));
                login::login(ch, None, cfg.browser.path.as_deref())
                    .await
                    .map_err(|e| format!("{e:#}"))
            };
            app.state.lock().await.clients.disconnect(ch);
            match res {
                Ok(()) => json_response(StatusCode::OK, json!({ "ok": true })),
                Err(e) => full(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "text/plain; charset=utf-8",
                    e,
                ),
            }
        }
        _ => json_response(StatusCode::NOT_FOUND, json!({ "error": "not found" })),
    }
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

async fn ask(app: Arc<App>, body: Value) -> Response<Body> {
    let Some((question, channels)) = ask_args(&body) else {
        return json_response(
            StatusCode::BAD_REQUEST,
            json!({ "error": "question and channels are required" }),
        );
    };
    let (tx, rx) = mpsc::unbounded_channel::<String>();
    // The channel futures are not Send, so the turn runs on this connection's task
    // rather than a spawned one; the events are collected and sent once the turn ends
    // (the browser's fetch hands the page the whole body anyway).
    run_turn(
        &question,
        &channels,
        body.get("conversation_state"),
        &app,
        &tx,
        Wire::Ndjson,
    )
    .await;
    drop(tx);
    let stream = futures_util::stream::unfold(rx, |mut rx| async move {
        rx.recv()
            .await
            .map(|line| (Ok::<_, Infallible>(Frame::data(Bytes::from(line))), rx))
    });
    Response::builder()
        .status(StatusCode::OK)
        .header("Content-Type", "application/x-ndjson; charset=utf-8")
        .header("Cache-Control", "no-cache")
        .body(BodyExt::boxed(StreamBody::new(stream)))
        .unwrap()
}

/// Wire format of a turn's events.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Wire {
    /// One JSON object per line (`/api/ask`).
    Ndjson,
    /// One SSE frame per event (`/api/ask/stream`).
    Sse,
}

/// Starts a turn and streams its events as SSE while it runs.
///
/// The turn runs in its own task on this thread's `LocalSet` (the channel
/// futures are not `Send`) and writes events into a channel that backs the
/// response body, so the browser sees each delta as it arrives. When the
/// browser goes away (Stop, Reset, a closed tab), hyper drops the body, the
/// receiving end closes, and the turn notices within 50 ms, drops the
/// in-flight channel tasks and disconnects those channels, so nothing keeps
/// running in the background.
fn ask_stream(app: Arc<App>, body: Value) -> Response<Body> {
    let Some((question, channels)) = ask_args(&body) else {
        return json_response(
            StatusCode::BAD_REQUEST,
            json!({ "error": "question and channels are required" }),
        );
    };
    let (tx, rx) = mpsc::unbounded_channel::<String>();
    tokio::task::spawn_local(async move {
        run_turn(
            &question,
            &channels,
            body.get("conversation_state"),
            &app,
            &tx,
            Wire::Sse,
        )
        .await;
    });
    let stream = futures_util::stream::unfold(rx, |mut rx| async move {
        rx.recv()
            .await
            .map(|frame| (Ok::<_, Infallible>(Frame::data(Bytes::from(frame))), rx))
    });
    Response::builder()
        .status(StatusCode::OK)
        .header("Content-Type", "text/event-stream; charset=utf-8")
        .header("Cache-Control", "no-cache")
        .header("Connection", "keep-alive")
        .header("X-Accel-Buffering", "no")
        .body(BodyExt::boxed(StreamBody::new(stream)))
        .unwrap()
}

fn ask_args(body: &Value) -> Option<(String, Vec<Channel>)> {
    let question = body["question"].as_str().unwrap_or("").trim().to_string();
    let channels: Vec<Channel> = body["channels"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| c.as_str())
        .filter_map(|id| Channel::ALL.iter().copied().find(|c| c.id() == id))
        .collect();
    if question.is_empty() || channels.is_empty() {
        None
    } else {
        Some((question, channels))
    }
}

async fn run_turn(
    question: &str,
    channels: &[Channel],
    resume: Option<&Value>,
    app: &App,
    tx: &mpsc::UnboundedSender<String>,
    wire: Wire,
) {
    if app.mock {
        mock_turn(question, channels, resume, app, tx, wire).await;
    } else {
        real_turn(question, channels, resume, app, tx, wire).await;
    }
}

/// A sink for one turn's events that writes them in the requested wire format.
#[derive(Clone)]
struct EventSink {
    tx: mpsc::UnboundedSender<String>,
    wire: Wire,
}

impl EventSink {
    fn send(&self, v: Value) {
        let out = match self.wire {
            Wire::Ndjson => line(v),
            Wire::Sse => sse::frame(&v),
        };
        let _ = self.tx.send(out);
    }

    /// Whether the client is gone: the response body (which owns the receiver)
    /// was dropped because the browser closed or aborted the request.
    fn is_closed(&self) -> bool {
        self.tx.is_closed()
    }
}

fn line(v: Value) -> String {
    let mut s = v.to_string();
    s.push('\n');
    s
}

async fn real_turn(
    question: &str,
    channels: &[Channel],
    resume: Option<&Value>,
    app: &App,
    tx: &mpsc::UnboundedSender<String>,
    wire: Wire,
) {
    // Serialize use of the server's account credentials (including token refresh).
    // Only legacy callers share channel clients; a GUI turn carries its own context.
    let mut legacy = app.state.lock().await;
    let mut isolated = Clients::default();
    let clients = if resume.is_some() {
        &mut isolated
    } else {
        &mut legacy.clients
    };
    if tx.is_closed() {
        return;
    }
    if resume.is_none() {
        app.cancel.store(false, Ordering::SeqCst);
    }
    let (cfg, cfg_path, kagi_session) = load_config_and_kagi();
    for &ch in channels {
        if !clients.is_connected(ch) {
            let r = connect_channel(
                clients,
                ch,
                resume.and_then(|state| pask_gui::conversations::channel_resume(state, ch)),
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
    let tx = &EventSink {
        tx: tx.clone(),
        wire,
    };
    let tx_delta = tx.clone();
    let on_delta = |ch: Channel, d: &str| {
        let mut guard = first_seen.lock().unwrap();
        let first_ms = *guard
            .entry(ch)
            .or_insert_with(|| started.elapsed().as_millis() as u64);
        tx_delta
            .send(json!({ "type": "delta", "channel": ch.id(), "delta": d, "first_ms": first_ms }));
    };

    let mut remaining: Vec<Channel> = channels.to_vec();
    let mut stopped = false;
    {
        let mut tasks = clients.ask_selected(question, &[], &on_delta, channels);
        loop {
            tokio::select! {
                next = tasks.next() => match next {
                    Some((ch, res)) => {
                        remaining.retain(|&c| c != ch);
                        let first_ms = first_seen.lock().unwrap().get(&ch).copied();
                        let total_ms = started.elapsed().as_millis() as u64;
                        let ev = match res {
                            Ok(Answer { text, related, sources }) => json!({
                                "type": "done", "channel": ch.id(), "text": text, "related": related,
                                "sources": sources, "first_ms": first_ms, "total_ms": total_ms,
                            }),
                            Err(e) => json!({
                                "type": "done", "channel": ch.id(), "error": format!("{e:#}"),
                                "first_ms": first_ms, "total_ms": total_ms,
                            }),
                        };
                        tx.send(ev);
                    }
                    None => break,
                },
                _ = tokio::time::sleep(Duration::from_millis(50)) => {
                    if (resume.is_none() && app.cancel.load(Ordering::SeqCst)) || tx.is_closed() {
                        stopped = true;
                        break;
                    }
                }
            }
        }
    }
    if stopped {
        let total_ms = started.elapsed().as_millis() as u64;
        for ch in remaining {
            clients.disconnect(ch);
            tx.send(json!({ "type": "stopped", "channel": ch.id(), "total_ms": total_ms }));
        }
    }
    if resume.is_some() {
        tx.send(json!({ "type": "conversation_state", "state": clients.state() }));
    }
    tx.send(json!({ "type": "turn_done" }));
}

async fn mock_turn(
    question: &str,
    channels: &[Channel],
    resume: Option<&Value>,
    app: &App,
    tx: &mpsc::UnboundedSender<String>,
    wire: Wire,
) {
    let tx = &EventSink {
        tx: tx.clone(),
        wire,
    };
    if resume.is_none() {
        app.cancel.store(false, Ordering::SeqCst);
    }
    let mut turns = resume
        .map(pask_gui::conversations::mock_turns)
        .unwrap_or_default();
    let started = Instant::now();
    let chunks: Vec<(Channel, Vec<String>)> = channels
        .iter()
        .map(|&ch| {
            let turn = turns.entry(ch).or_default();
            *turn = turn.saturating_add(1);
            let followup = if *turn > 1 {
                format!("第 {turn} 轮追问上下文已保持。\n\n")
            } else {
                String::new()
            };
            let text = format!(
                "### {} · 回答\n\n{followup}已收到问题：**{question}**。（pask-web mock）\n",
                ch.label()
            );
            (ch, text.split_inclusive('\n').map(str::to_string).collect())
        })
        .collect();
    let max_steps = chunks.iter().map(|(_, p)| p.len()).max().unwrap_or(0);
    let mut done: Vec<Channel> = Vec::new();
    for step in 0..max_steps {
        tokio::time::sleep(Duration::from_millis(18)).await;
        if (resume.is_none() && app.cancel.load(Ordering::SeqCst)) || tx.is_closed() {
            let total_ms = started.elapsed().as_millis() as u64;
            for &ch in channels {
                if !done.contains(&ch) {
                    tx.send(json!({ "type": "stopped", "channel": ch.id(), "total_ms": total_ms }));
                }
            }
            return;
        }
        for (ch, parts) in &chunks {
            if let Some(piece) = parts.get(step) {
                tx.send(json!({
                    "type": "delta", "channel": ch.id(), "delta": piece,
                    "first_ms": started.elapsed().as_millis() as u64,
                }));
            }
            if step + 1 == parts.len() {
                done.push(*ch);
                let text: String = parts.concat();
                tx.send(json!({
                    "type": "done", "channel": ch.id(), "text": text, "related": [], "sources": null,
                    "first_ms": started.elapsed().as_millis() as u64,
                    "total_ms": started.elapsed().as_millis() as u64,
                }));
            }
        }
    }
    if resume.is_some() {
        tx.send(json!({ "type": "conversation_state", "state": pask_gui::conversations::mock_state(&turns) }));
    }
    tx.send(json!({ "type": "turn_done" }));
}

fn mime(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "wasm" => "application/wasm",
        "json" => "application/json",
        "webmanifest" => "application/manifest+json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "ico" => "image/x-icon",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

/// Serves files of the web build, preferring the precompressed .br / .gz copies
/// that nsh package --target web writes next to each file.
fn serve_static(dir: &Path, path: &str, headers: &hyper::HeaderMap) -> Response<Body> {
    let rel = path.trim_start_matches('/');
    if rel.split('/').any(|seg| seg == "..") {
        return full(StatusCode::FORBIDDEN, "text/plain", "forbidden");
    }
    let mut file = if rel.is_empty() {
        dir.join("index.html")
    } else {
        dir.join(rel)
    };
    if file.is_dir() {
        file = file.join("index.html");
    }
    if !file.is_file() {
        if Path::new(rel).extension().is_none() {
            file = dir.join("index.html");
        } else {
            return full(StatusCode::NOT_FOUND, "text/plain", "not found");
        }
    }
    let accept = headers
        .get("accept-encoding")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let mut encoding = None;
    let mut chosen = file.clone();
    for (enc, ext) in [("br", "br"), ("gzip", "gz")] {
        let candidate = PathBuf::from(format!("{}.{ext}", file.display()));
        if accept.split(',').any(|e| e.trim().starts_with(enc)) && candidate.is_file() {
            encoding = Some(enc);
            chosen = candidate;
            break;
        }
    }
    let Ok(bytes) = std::fs::read(&chosen) else {
        return full(StatusCode::NOT_FOUND, "text/plain", "not found");
    };
    let cache = if file.file_name().is_some_and(|n| n == "index.html") {
        "no-cache"
    } else {
        "public, max-age=3600"
    };
    let mut b = Response::builder()
        .status(StatusCode::OK)
        .header("Content-Type", mime(&file))
        .header("Cache-Control", cache)
        .header("Vary", "Accept-Encoding");
    if let Some(enc) = encoding {
        b = b.header("Content-Encoding", enc);
    }
    b.body(Full::new(Bytes::from(bytes)).boxed()).unwrap()
}
