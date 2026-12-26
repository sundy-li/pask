//! Native desktop GUI for `pask`, built with Native Shell (NSH).
//!
//! Layout mirrors the `pask` TUI while following native desktop UI/UX principles:
//! - Elevated top toolbar with brand anchor, channel selector pills (with login status dots),
//!   and subordinate utility controls (Solo, New Chat, History, Logins, Theme)
//! - Side-by-side channel cards over a subtle canvas backdrop, with structured headers,
//!   timing/status pills, comfortable Markdown reading typography, and clickable follow-up chips
//! - Anchored bottom composer with aligned primary Ask/Stop CTA and clear keyboard hints

pub mod android_cookies;
pub mod attach;
#[cfg(not(target_arch = "wasm32"))]
pub mod backend;
#[cfg(target_arch = "wasm32")]
#[path = "backend_web.rs"]
pub mod backend;
#[doc(hidden)]
pub mod conversations;
pub mod desktop;
pub mod mobile;
pub mod palette;
pub mod sse;
pub mod state;

use nsh_core::time::Instant;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use nsh_core::element::desktop::window as app_window;
use nsh_core::platform::Os;
use nsh_core::prelude::*;
use pask_cli::{Channel, Image, LoginState, config};

use backend::{BackendCmd, BackendEvent, spawn_backend};
use mobile::{MobileAppProps, render_mobile_app};
use state::{
    ChannelColumn, ColumnStatus, LayoutMode, MobileTab, ThemeMode, TurnEntry, cycle_focus,
    resolve_layout_mode,
};

#[native_module("pask/native")]
fn native(registry: &mut Registry) {
    registry.register::<App>();
}

fn default_channels() -> Vec<Channel> {
    if let Ok(raw) = std::env::var("PASK_GUI_CHANNELS") {
        let parsed: Vec<Channel> = raw
            .split(',')
            .filter_map(|s| match s.trim() {
                "qq" => Some(Channel::Qq),
                "metaso" => Some(Channel::Metaso),
                "glm" => Some(Channel::Glm),
                "kimi" => Some(Channel::Kimi),
                "kagi" => Some(Channel::Kagi),
                "gpt" => Some(Channel::Gpt),
                "gemini" => Some(Channel::Gemini),
                "doubao" => Some(Channel::Doubao),
                _ => None,
            })
            .collect();
        if !parsed.is_empty() {
            return parsed;
        }
    }
    if let Ok((cfg, _)) = config::load(None)
        && !cfg.channels.is_empty()
    {
        return cfg.channels;
    }
    if cfg!(target_os = "android") || os() == Os::Android {
        vec![Channel::Qq, Channel::Metaso, Channel::Glm, Channel::Kimi]
    } else {
        vec![Channel::Qq, Channel::Metaso, Channel::Glm, Channel::Doubao]
    }
}

fn default_window_size() -> Size<Points> {
    if let Ok(raw) = std::env::var("PASK_GUI_SIZE") {
        let mut parts = raw.trim().split(['x', 'X', ',']);
        if let (Some(w), Some(h)) = (
            parts.next().and_then(|s| s.trim().parse::<f32>().ok()),
            parts.next().and_then(|s| s.trim().parse::<f32>().ok()),
        ) && w >= 320.0
            && h >= 480.0
        {
            return size(px(w), px(h));
        }
    }
    if std::env::var("PASK_GUI_LAYOUT")
        .ok()
        .map(|s| s.trim().eq_ignore_ascii_case("mobile"))
        .unwrap_or(false)
    {
        return size(px(412.0), px(915.0));
    }
    size(px(1280.0), px(800.0))
}

fn copy_answer(text: String, key: (Channel, usize), copied_turn: Signal<Option<(Channel, usize)>>) {
    if text.trim().is_empty() {
        return;
    }
    spawn(async move {
        if !matches!(set_clipboard_text(text).await, ClipboardWrite::Failed) {
            copied_turn.set(Some(key));
            set_timeout(Duration::from_millis(1500), move || {
                if copied_turn.get() == Some(key) {
                    copied_turn.set(None);
                }
            });
        }
    });
}

fn initial_theme_mode() -> ThemeMode {
    match std::env::var("PASK_GUI_THEME")
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "light" => ThemeMode::Light,
        "dark" => ThemeMode::Dark,
        _ => ThemeMode::System,
    }
}

#[component]
pub fn App() -> impl IntoElement {
    if cfg!(target_os = "android") || os() == Os::Android {
        if let Some(dir) = data_dir() {
            config::set_data_dir(dir);
        }
    }

    let (backend, mut ev_rx) = spawn_backend();
    let backend_stored = stored(backend.clone());

    let initial_selected = default_channels();
    let initial_focus = initial_selected.first().copied().unwrap_or(Channel::Qq);
    let initial_theme = initial_theme_mode();
    if initial_theme != ThemeMode::System {
        let appearance = match initial_theme {
            ThemeMode::Light => Appearance::Light,
            ThemeMode::Dark => Appearance::Dark,
            ThemeMode::System => Appearance::System,
        };
        set_color_scheme(appearance);
    }

    let selected_channels: Signal<Vec<Channel>> = signal(initial_selected);
    let focused_channel: Signal<Channel> = signal(initial_focus);
    let solo_mode: Signal<bool> = signal(false);
    let theme_mode: Signal<ThemeMode> = signal(initial_theme);
    let show_login_panel: Signal<bool> = signal(false);
    let show_history_panel: Signal<bool> = signal(false);
    let show_channel_picker: Signal<bool> = signal(false);
    let webview_login_channel: Signal<Option<Channel>> = signal(None);
    let mobile_tab: Signal<MobileTab> = signal(MobileTab::Channel(initial_focus));
    let layout_env_override: Option<String> = std::env::var("PASK_GUI_LAYOUT").ok();

    let input_text: Signal<String> = signal(String::new());
    // Images attached to the next question (`attach`).
    let attachments: Signal<Vec<Image>> = signal(Vec::new());
    // Up/down recalls prompts; History opens a saved conversation instead.
    let history: Signal<Vec<String>> = signal(Vec::new());
    let saved = conversations::load();
    let last_chat_id = signal(saved.iter().map(|chat| chat.id).max().unwrap_or(0));
    let conversations = signal(saved);
    let active_chat: Signal<Option<usize>> = signal(None);
    let chat_questions: Signal<Vec<String>> = signal(Vec::new());
    let resume = signal(serde_json::json!({}));
    let history_idx: Signal<Option<usize>> = signal(None);
    let draft_before_history: Signal<String> = signal(String::new());

    let answering: Signal<bool> = signal(false);
    let turn_started: Signal<Option<Instant>> = signal(None);
    let turn_counter: Signal<usize> = signal(0);
    let notice: Signal<Option<String>> = signal(None);
    let copied_turn: Signal<Option<(Channel, usize)>> = signal(None);
    let logging_in_channel: Signal<Option<Channel>> = signal(None);

    let mut initial_cols = HashMap::new();
    for &ch in Channel::ALL {
        let initial_login = if ch == Channel::Qq {
            LoginState::NoLoginNeeded
        } else if ch.requires_login() {
            LoginState::NeedsLogin
        } else {
            LoginState::Guest
        };
        initial_cols.insert(ch, ChannelColumn::new(ch, initial_login));
    }
    let columns: Signal<HashMap<Channel, ChannelColumn>> = signal(initial_cols);

    // Helper: compute visible channels (either all selected, or just the focused channel in solo mode).
    let visible_channels = computed(move || {
        let sel = selected_channels.get();
        if solo_mode.get() {
            let f = focused_channel.get();
            if sel.contains(&f) {
                vec![f]
            } else {
                sel.into_iter().take(1).collect()
            }
        } else {
            sel
        }
    });

    // Helper closure for starting a new conversation.
    let do_reset = {
        let backend = backend.clone();
        move || {
            if answering.get() {
                notice.set(Some("Already answering — click Stop first".into()));
                return;
            }
            let empty = serde_json::json!({});
            backend.send(BackendCmd::Restore(empty.clone()));
            resume.set(empty);
            active_chat.set(None);
            chat_questions.set(Vec::new());
            columns.update(conversations::clear);
            input_text.set(String::new());
            attachments.set(Vec::new());
            history_idx.set(None);
            copied_turn.set(None);
            show_history_panel.set(false);
            notice.set(Some("Started a new conversation".into()));
        }
    };

    let open_chat: Rc<dyn Fn(usize)> = Rc::new(move |id| {
        if answering.get() {
            notice.set(Some("Already answering — click Stop first".into()));
            return;
        }
        conversations.with(|list| {
            let Some(chat) = list.iter().find(|chat| chat.id == id) else {
                return;
            };
            active_chat.set(Some(id));
            chat_questions.set(chat.questions.clone());
            resume.set(chat.resume.clone());
            backend_stored.with(|b| b.send(BackendCmd::Restore(chat.resume.clone())));
            columns.update(|map| chat.restore(map));
            turn_counter.update(|n| *n = (*n).max(chat.last_turn_id()));
            selected_channels.set(chat.channels.clone());
            if let Some(&ch) = chat.channels.first() {
                focused_channel.set(ch);
                mobile_tab.set(MobileTab::Channel(ch));
            }
            solo_mode.set(false);
            input_text.set(String::new());
            attachments.set(Vec::new());
            history_idx.set(None);
            copied_turn.set(None);
            show_history_panel.set(false);
            notice.set(None);
        });
    });

    // Helper closure for submitting a question or slash command.
    let submit_question = {
        let backend = backend.clone();
        let do_reset = do_reset.clone();
        move |raw: String| {
            let q = raw.trim().to_string();
            if q.is_empty() {
                return;
            }
            if answering.get() {
                notice.set(Some("Already answering — click Stop first".into()));
                return;
            }

            input_text.set(String::new());
            history_idx.set(None);

            match q.as_str() {
                "/new" => {
                    do_reset();
                    return;
                }
                "/solo" => {
                    solo_mode.update(|v| *v = !*v);
                    return;
                }
                "/help" => {
                    notice.set(Some(
                        "Commands: /new (reset chat), /solo (toggle single column) · Keys: Tab focus, Ctrl-O solo, ↑↓ history"
                            .into(),
                    ));
                    return;
                }
                _ => {}
            }

            let targets = visible_channels.get();
            if targets.is_empty() {
                notice.set(Some("Select at least one channel first".into()));
                return;
            }

            history.update(|h| {
                if h.last().map(String::as_str) != Some(q.as_str()) {
                    h.push(q.clone());
                }
            });

            if active_chat.get().is_none() {
                let id = last_chat_id.get() + 1;
                last_chat_id.set(id);
                active_chat.set(Some(id));
            }
            chat_questions.update(|questions| questions.push(q.clone()));

            let images = attachments.get();
            attachments.set(Vec::new());
            let image_uris: Vec<String> = images.iter().map(attach::data_uri).collect();

            let next_id = turn_counter.get() + 1;
            turn_counter.set(next_id);
            let now = Instant::now();
            turn_started.set(Some(now));
            answering.set(true);
            notice.set(None);
            if !images.is_empty() && !targets.iter().any(|ch| ch.supports_images()) {
                notice.set(Some(
                    "图片目前只能发给豆包，其他渠道会回答“暂不支持图片”".into(),
                ));
            }

            columns.update(|map| {
                for &ch in &targets {
                    if let Some(col) = map.get_mut(&ch) {
                        col.status = ColumnStatus::Answering;
                        col.first_ms = None;
                        col.total_ms = 0;
                        col.turns.push(TurnEntry {
                            id: next_id,
                            question: q.clone(),
                            markdown: String::new(),
                            error: None,
                            sources: None,
                            related: Vec::new(),
                            images: image_uris.clone(),
                        });
                    }
                }
            });

            backend.send(BackendCmd::Ask {
                question: q,
                images,
                channels: targets,
            });
        }
    };

    // Listen to backend streaming events on the NSH engine thread.
    spawn(async move {
        while let Some(ev) = ev_rx.recv().await {
            match ev {
                BackendEvent::LoginStatus(list) => {
                    columns.update(|map| {
                        for (ch, st) in list {
                            if let Some(col) = map.get_mut(&ch) {
                                col.login_state = st;
                            }
                        }
                    });
                }
                BackendEvent::LoginStarted(ch) => {
                    logging_in_channel.set(Some(ch));
                    notice.set(Some(format!(
                        "Opening browser to log in to {}… complete sign-in in the browser window",
                        ch.label()
                    )));
                }
                BackendEvent::LoginFinished { channel, result } => {
                    logging_in_channel.set(None);
                    match result {
                        Ok(()) => notice.set(Some(format!("Updated {} session", channel.label()))),
                        Err(err) => {
                            notice.set(Some(format!("{} login failed: {err}", channel.label())))
                        }
                    }
                }
                BackendEvent::LogoutFinished { channel, result } => {
                    let still_logged_in = columns.with(|map| {
                        map.get(&channel)
                            .is_some_and(|col| col.login_state == LoginState::LoggedIn)
                    });
                    let message = match result {
                        Err(err) => format!("{} 退出失败：{err}", channel.label()),
                        Ok(()) if still_logged_in && channel == Channel::Metaso =>
                            "已清除秘塔保存的会话，但仍在使用 [metaso] cookie。移除该配置后才能以访客身份使用。".into(),
                        Ok(()) if still_logged_in => format!("已清除 {} 保存的会话，但仍有其他配置提供登录凭据。", channel.label()),
                        Ok(()) => format!("已退出 {}", channel.label()),
                    };
                    notice.set(Some(message));
                }
                BackendEvent::Delta {
                    channel,
                    delta,
                    first_ms,
                } => {
                    let elapsed = turn_started
                        .get()
                        .map(|t| t.elapsed().as_millis() as u64)
                        .unwrap_or(0);
                    columns.update(|map| {
                        if let Some(col) = map.get_mut(&channel) {
                            if col.first_ms.is_none() {
                                col.first_ms = first_ms;
                            }
                            col.total_ms = elapsed;
                            if let Some(turn) = col.turns.last_mut() {
                                turn.markdown.push_str(&delta);
                            }
                        }
                    });
                }
                BackendEvent::ChannelDone {
                    channel,
                    answer,
                    first_ms,
                    total_ms,
                } => {
                    columns.update(|map| {
                        if let Some(col) = map.get_mut(&channel) {
                            col.first_ms = first_ms.or(col.first_ms);
                            col.total_ms = total_ms;
                            match answer {
                                Ok(ans) => {
                                    col.status = ColumnStatus::Done;
                                    if let Some(turn) = col.turns.last_mut() {
                                        if !ans.text.trim().is_empty() {
                                            turn.markdown = ans.text;
                                        }
                                        turn.sources = ans.sources;
                                        turn.related = ans.related;
                                    }
                                }
                                Err(err) => {
                                    col.status = ColumnStatus::Error;
                                    if let Some(turn) = col.turns.last_mut() {
                                        turn.error = Some(err);
                                    }
                                }
                            }
                        }
                    });
                }
                BackendEvent::ChannelStopped { channel, total_ms } => {
                    columns.update(|map| {
                        if let Some(col) = map.get_mut(&channel) {
                            col.status = ColumnStatus::Stopped;
                            col.total_ms = total_ms;
                        }
                    });
                }
                BackendEvent::ConversationState(updates) => {
                    resume.update(|state| conversations::merge_resume(state, &updates));
                }
                BackendEvent::TurnDone => {
                    if let Some(id) = active_chat.get() {
                        let entry = columns.with(|map| {
                            let mut channels = selected_channels.get();
                            for &ch in Channel::ALL {
                                if !channels.contains(&ch)
                                    && map.get(&ch).is_some_and(|c| !c.turns.is_empty())
                                {
                                    channels.push(ch);
                                }
                            }
                            conversations::Conversation::capture(
                                id,
                                chat_questions.get(),
                                channels,
                                resume.get(),
                                map,
                            )
                        });
                        conversations.update(|list| conversations::record(list, entry));
                        if !conversations.with(|list| conversations::save(list)) {
                            notice.set(Some(
                                "本地存储空间不足，部分历史仅在本次运行中保留。".into(),
                            ));
                        }
                    }
                    turn_started.set(None);
                    answering.set(false);
                }
            }
        }
    });

    // Live elapsed timer tick while answering so headers count up like the TUI.
    set_interval(Duration::from_millis(120), move || {
        if answering.get()
            && let Some(started) = turn_started.get()
        {
            let elapsed = started.elapsed().as_millis() as u64;
            columns.update(|map| {
                for col in map.values_mut() {
                    if col.status == ColumnStatus::Answering {
                        col.total_ms = elapsed;
                    }
                }
            });
        }
    });

    // Optional initial query from env var (useful for CLI launch or automated screenshot tests).
    if let Ok(initial_q) = std::env::var("PASK_GUI_INITIAL_QUERY")
        && !initial_q.trim().is_empty()
    {
        let submit = submit_question.clone();
        set_timeout(Duration::from_millis(250), move || {
            submit(initial_q);
        });
    }

    // Global keyboard shortcuts matching the TUI.
    on_key("ctrl+o", move |_| {
        solo_mode.update(|v| *v = !*v);
    });
    on_key("tab", move |_| {
        let vis = visible_channels.get();
        let next = cycle_focus(&vis, focused_channel.get(), true);
        focused_channel.set(next);
    });
    on_key("shift+tab", move |_| {
        let vis = visible_channels.get();
        let next = cycle_focus(&vis, focused_channel.get(), false);
        focused_channel.set(next);
    });
    on_key("escape", move |_| {
        if webview_login_channel.get().is_some() {
            webview_login_channel.set(None);
        } else if answering.get() {
            backend_stored.with(|b| b.send(BackendCmd::Stop));
        } else {
            show_channel_picker.set(false);
            show_login_panel.set(false);
            show_history_panel.set(false);
        }
    });
    on_back_press(move || {
        if webview_login_channel.get().is_some() {
            webview_login_channel.set(None);
            return true;
        }
        if show_channel_picker.get() {
            show_channel_picker.set(false);
            return true;
        }
        if show_history_panel.get() {
            show_history_panel.set(false);
            return true;
        }
        if show_login_panel.get() {
            show_login_panel.set(false);
            return true;
        }
        false
    });
    on_key("up", move |_| {
        let hist = history.get();
        if hist.is_empty() || input_text.get().contains('\n') {
            return;
        }
        let next_idx = match history_idx.get() {
            None => {
                draft_before_history.set(input_text.get());
                hist.len() - 1
            }
            Some(0) => 0,
            Some(i) => i - 1,
        };
        history_idx.set(Some(next_idx));
        input_text.set(hist[next_idx].clone());
    });
    on_key("down", move |_| {
        let hist = history.get();
        let Some(cur) = history_idx.get() else {
            return;
        };
        if input_text.get().contains('\n') {
            return;
        }
        if cur + 1 >= hist.len() {
            history_idx.set(None);
            input_text.set(draft_before_history.get());
        } else {
            let next_idx = cur + 1;
            history_idx.set(Some(next_idx));
            input_text.set(hist[next_idx].clone());
        }
    });

    let submit_rc: Rc<dyn Fn(String)> = Rc::new(submit_question.clone());
    let reset_rc: Rc<dyn Fn()> = Rc::new(do_reset.clone());

    let sidebar_preference: Signal<Option<bool>> = signal(None);
    let sidebar_width = signal(desktop::SIDEBAR_W);
    let channel_widths = signal(HashMap::new());

    let desktop_props = desktop::DesktopAppProps {
        selected_channels,
        focused_channel,
        solo_mode,
        theme_mode,
        show_login_panel,
        show_history_panel,
        sidebar_preference,
        sidebar_width,
        channel_widths,
        input_text,
        attachments,
        conversations,
        active_chat,
        open_chat: open_chat.clone(),
        answering,
        notice,
        copied_turn,
        logging_in_channel,
        columns,
        backend_stored,
        submit_question: submit_rc.clone(),
        do_reset: reset_rc.clone(),
    };

    let mobile_props = MobileAppProps {
        selected_channels,
        focused_channel,
        active_tab: mobile_tab,
        theme_mode,
        show_channel_picker,
        webview_login_channel,
        show_login_panel,
        show_history_panel,
        input_text,
        attachments,
        conversations,
        active_chat,
        open_chat,
        answering,
        notice,
        copied_turn,
        logging_in_channel,
        columns,
        backend_stored,
        submit_question: submit_rc,
        do_reset: reset_rc,
    };

    let is_mobile = move || {
        let is_mobile_os = cfg!(target_os = "android") || os() == Os::Android;
        let width_pt = window().width.0;
        resolve_layout_mode(layout_env_override.as_deref(), is_mobile_os, width_pt)
            == LayoutMode::Mobile
    };

    let content = move || {
        let mobile_props = mobile_props.clone();
        let is_mobile_for_m = is_mobile.clone();
        let is_mobile_for_d = is_mobile.clone();
        view()
            .w_full()
            .h_full()
            .flex_col()
            .child(when(is_mobile_for_m, move || {
                render_mobile_app(mobile_props.clone())
            }))
            .child(when(move || !is_mobile_for_d(), {
                let desktop_props = desktop_props.clone();
                move || desktop::render_desktop_app(desktop_props.clone())
            }))
    };

    app_window()
        .id("main")
        .title("pask")
        .default_size(default_window_size())
        .content(content)
}
