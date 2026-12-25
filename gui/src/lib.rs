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
pub mod mobile;
pub mod palette;
pub mod sse;
pub mod state;

use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;
use nsh_core::time::Instant;

use nsh_base::input;
use nsh_base::text_view::{MarkdownOptions, TextViewLinks, text_view};
use nsh_core::element::desktop::window as app_window;
use nsh_core::platform::Os;
use nsh_core::prelude::*;
use pask_cli::{Channel, Image, LoginState, config};

use backend::{BackendCmd, BackendEvent, BackendHandle, spawn_backend};
use palette::Palette;
use mobile::{MobileAppProps, render_mobile_app};
use state::{
    ChannelColumn, ColumnStatus, LayoutMode, MobileTab, ThemeMode, TurnEntry, cycle_focus,
    login_state_label, merge_related, question_markdown, resolve_layout_mode,
    split_follow_up_prompts, toggle_channel,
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

fn pal() -> Palette {
    Palette::for_dark(dark())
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
    let history: Signal<Vec<String>> = signal(Vec::new());
    let history_idx: Signal<Option<usize>> = signal(None);
    let draft_before_history: Signal<String> = signal(String::new());

    let answering: Signal<bool> = signal(false);
    let turn_started: Signal<Option<Instant>> = signal(None);
    let turn_counter: Signal<usize> = signal(0);
    let notice: Signal<Option<String>> = signal(None);
    let copied_channel: Signal<Option<Channel>> = signal(None);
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
            backend.send(BackendCmd::Reset);
            answering.set(false);
            turn_started.set(None);
            columns.update(|map| {
                for col in map.values_mut() {
                    col.status = ColumnStatus::Idle;
                    col.first_ms = None;
                    col.total_ms = 0;
                    col.turns.clear();
                }
            });
            notice.set(Some("Started a new conversation".into()));
        }
    };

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
                notice.set(Some("图片目前只能发给豆包，其他渠道会回答“暂不支持图片”".into()));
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
                BackendEvent::TurnDone => {
                    answering.set(false);
                    turn_started.set(None);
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

    let desktop_content = move || {
        let submit_for_input = submit_question.clone();
        let submit_for_btn = submit_question.clone();
        let do_reset_btn = do_reset.clone();

        view()
            .flex_1()
            .flex_col()
            .bg(move || pal().canvas)
            .text_color(move || pal().text_primary)
            // === TOP TOOLBAR ===
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px(px(16.0))
                    .py(px(10.0))
                    .gap(px(12.0))
                    .border_b_1()
                    .border_color(move || pal().border)
                    .bg(move || pal().surface)
                    // Left: brand mark + divider + channel selector pills
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .flex_wrap()
                            .gap(px(6.0))
                            .flex_1()
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(7.0))
                                    .pr(px(4.0))
                                    .child(
                                        view()
                                            .w(px(9.0))
                                            .h(px(9.0))
                                            .rounded(px(3.0))
                                            .bg(move || pal().accent),
                                    )
                                    .child(
                                        text("pask")
                                            .text_size(px(16.0))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(move || pal().text_primary),
                                    ),
                            )
                            // Vertical hairline divider between brand and channels
                            .child(
                                view()
                                    .w(px(1.0))
                                    .h(px(18.0))
                                    .mx(px(4.0))
                                    .bg(move || pal().border),
                            )
                            .children(Channel::ALL.iter().copied().map(move |ch| {
                                let is_selected = move || selected_channels.get().contains(&ch);
                                let login_st = move || {
                                    columns
                                        .get()
                                        .get(&ch)
                                        .map(|c| c.login_state)
                                        .unwrap_or(LoginState::Guest)
                                };
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(6.0))
                                    .px(px(11.0))
                                    .py(px(5.0))
                                    .rounded(px(999.0))
                                    .border_1()
                                    .border_color(move || {
                                        if is_selected() {
                                            pal().accent_border
                                        } else {
                                            pal().border_subtle
                                        }
                                    })
                                    .bg(move || {
                                        if is_selected() {
                                            pal().accent_soft
                                        } else {
                                            pal().surface_subtle
                                        }
                                    })
                                    .hover(|s| s.opacity(0.86))
                                    .cursor_pointer()
                                    .on_press(move || {
                                        let next = toggle_channel(&selected_channels.get(), ch);
                                        selected_channels.set(next.clone());
                                        if !next.contains(&focused_channel.get())
                                            && let Some(&first) = next.first()
                                        {
                                            focused_channel.set(first);
                                        }
                                    })
                                    .child(
                                        view()
                                            .w(px(6.5))
                                            .h(px(6.5))
                                            .rounded(px(999.0))
                                            .bg(move || pal().login_dot(login_st())),
                                    )
                                    .child(
                                        text(ch.label())
                                            .text_size(px(12.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(move || {
                                                if is_selected() {
                                                    pal().accent_text
                                                } else {
                                                    pal().text_secondary
                                                }
                                            }),
                                    )
                            })),
                    )
                    // Right: subordinate utility controls
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .child(toolbar_btn(
                                move || {
                                    if solo_mode.get() {
                                        "All Columns".to_string()
                                    } else {
                                        "Solo".to_string()
                                    }
                                },
                                move || solo_mode.get(),
                                move || solo_mode.update(|v| *v = !*v),
                            ))
                            .child(toolbar_btn(
                                move || "New Chat".to_string(),
                                move || false,
                                do_reset_btn,
                            ))
                            .child(toolbar_btn(
                                move || format!("History ({})", history.get().len()),
                                move || show_history_panel.get(),
                                move || {
                                    show_login_panel.set(false);
                                    show_history_panel.update(|v| *v = !*v);
                                },
                            ))
                            .child(toolbar_btn(
                                move || "Logins".to_string(),
                                move || show_login_panel.get(),
                                move || {
                                    show_history_panel.set(false);
                                    show_login_panel.update(|v| *v = !*v);
                                    backend_stored.with(|b| b.send(BackendCmd::RefreshLogin));
                                },
                            ))
                            .child(toolbar_btn(
                                move || theme_mode.get().label().to_string(),
                                move || false,
                                move || {
                                    let next = theme_mode.get().next();
                                    theme_mode.set(next);
                                    let appearance = match next {
                                        ThemeMode::System => Appearance::System,
                                        ThemeMode::Light => Appearance::Light,
                                        ThemeMode::Dark => Appearance::Dark,
                                    };
                                    set_color_scheme(appearance);
                                },
                            )),
                    ),
            )
            // === OPTIONAL LOGIN MANAGER DRAWER ===
            .child(when(
                move || show_login_panel.get(),
                move || {
                    view()
                        .flex_col()
                        .gap(px(10.0))
                        .px(px(16.0))
                        .py(px(12.0))
                        .border_b_1()
                        .border_color(move || pal().border)
                        .bg(move || pal().surface_subtle)
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .child(
                                    text("Channel Login Status (opens browser via pask login)")
                                        .text_size(px(13.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || pal().text_primary),
                                )
                                .child(toolbar_btn(
                                    move || "Close".to_string(),
                                    move || false,
                                    move || show_login_panel.set(false),
                                )),
                        )
                        .child(
                            view()
                                .flex_row()
                                .flex_wrap()
                                .gap(px(8.0))
                                .children(
                                    Channel::ALL
                                        .iter()
                                        .copied()
                                        .filter(|ch| ch.supports_login())
                                        .map(move |ch| {
                                            let st = move || {
                                                columns
                                                    .get()
                                                    .get(&ch)
                                                    .map(|c| c.login_state)
                                                    .unwrap_or(LoginState::NeedsLogin)
                                            };
                                            let busy = move || logging_in_channel.get() == Some(ch);
                                            view()
                                                .flex_row()
                                                .items_center()
                                                .gap(px(8.0))
                                                .px(px(12.0))
                                                .py(px(8.0))
                                                .rounded(px(10.0))
                                                .border_1()
                                                .border_color(move || pal().border)
                                                .bg(move || pal().surface)
                                                .child(
                                                    view()
                                                        .w(px(7.5))
                                                        .h(px(7.5))
                                                        .rounded(px(999.0))
                                                        .bg(move || pal().login_dot(st())),
                                                )
                                                .child(
                                                    text(ch.label())
                                                        .text_size(px(12.5))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(move || pal().text_primary),
                                                )
                                                .child(
                                                    text(move || login_state_label(st()))
                                                        .text_size(px(11.5))
                                                        .text_color(move || pal().text_muted),
                                                )
                                                .child(
                                                    view()
                                                        .px(px(10.0))
                                                        .py(px(4.0))
                                                        .rounded(px(6.0))
                                                        .bg(move || pal().accent)
                                                        .hover(|s| s.opacity(0.88))
                                                        .cursor_pointer()
                                                        .on_press(move || {
                                                            if !busy() {
                                                                backend_stored.with(|b| {
                                                                    b.send(BackendCmd::Login(ch))
                                                                });
                                                            }
                                                        })
                                                        .child(
                                                            text(move || {
                                                                if busy() {
                                                                    "Logging in…"
                                                                } else {
                                                                    "Login"
                                                                }
                                                            })
                                                            .text_size(px(11.5))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(white()),
                                                        ),
                                                )
                                                .child(when(
                                                    move || st() == LoginState::LoggedIn,
                                                    move || {
                                                        view()
                                                            .px(px(9.0))
                                                            .py(px(4.0))
                                                            .rounded(px(6.0))
                                                            .border_1()
                                                            .border_color(move || pal().border)
                                                            .bg(move || pal().surface_subtle)
                                                            .hover(|s| s.opacity(0.85))
                                                            .cursor_pointer()
                                                            .on_press(move || {
                                                                backend_stored.with(|b| {
                                                                    b.send(BackendCmd::Logout(ch))
                                                                });
                                                            })
                                                            .child(
                                                                text("Logout")
                                                                    .text_size(px(11.5))
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .text_color(move || {
                                                                        pal().text_secondary
                                                                    }),
                                                            )
                                                    },
                                                ))
                                        }),
                                ),
                        )
                },
            ))
            // === OPTIONAL HISTORY DRAWER ===
            .child(when(
                move || show_history_panel.get(),
                move || {
                    view()
                        .flex_col()
                        .gap(px(10.0))
                        .px(px(16.0))
                        .py(px(12.0))
                        .border_b_1()
                        .border_color(move || pal().border)
                        .bg(move || pal().surface_subtle)
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .child(
                                    text("Recent Questions (click to reuse)")
                                        .text_size(px(13.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || pal().text_primary),
                                )
                                .child(toolbar_btn(
                                    move || "Close".to_string(),
                                    move || false,
                                    move || show_history_panel.set(false),
                                )),
                        )
                        .child(when(
                            move || history.get().is_empty(),
                            move || {
                                text("No questions asked yet in this session.")
                                    .text_size(px(12.5))
                                    .text_color(move || pal().text_muted)
                            },
                        ))
                        .child(
                            view().flex_row().flex_wrap().gap(px(8.0)).child(each(
                                move || history.get(),
                                |q| q.clone(),
                                move |q_sig, _| {
                                    view()
                                        .px(px(11.0))
                                        .py(px(6.0))
                                        .rounded(px(8.0))
                                        .border_1()
                                        .border_color(move || pal().border)
                                        .bg(move || pal().surface)
                                        .hover(|s| s.opacity(0.85))
                                        .cursor_pointer()
                                        .on_press(move || {
                                            input_text.set(q_sig.get());
                                            show_history_panel.set(false);
                                        })
                                        .child(
                                            text(move || q_sig.get())
                                                .text_size(px(12.5))
                                                .text_color(move || pal().text_primary),
                                        )
                                },
                            )),
                        )
                },
            ))
            // === SIDE-BY-SIDE CHANNEL COLUMNS ===
            .child(
                view()
                    .flex_1()
                    .flex_row()
                    .gap(px(12.0))
                    .p(px(12.0))
                    .min_h(px(0.0))
                    .child(each(
                        visible_channels,
                        |ch| *ch,
                        move |ch_sig, _| {
                            let ch = ch_sig.get();
                            channel_column_view(
                                ch,
                                columns,
                                focused_channel,
                                solo_mode,
                                copied_channel,
                                input_text,
                                backend_stored,
                            )
                        },
                    )),
            )
            // === NOTICE BANNER (WHEN PRESENT) ===
            .child(when(
                move || notice.get().is_some(),
                move || {
                    view()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .px(px(16.0))
                        .py(px(7.0))
                        .bg(move || pal().surface_subtle)
                        .border_t_1()
                        .border_color(move || pal().border)
                        .child(
                            text(move || notice.get().unwrap_or_default())
                                .text_size(px(12.0))
                                .text_color(move || pal().text_secondary),
                        )
                        .child(
                            view()
                                .px(px(8.0))
                                .py(px(3.0))
                                .rounded(px(6.0))
                                .hover(|s| s.opacity(0.8))
                                .cursor_pointer()
                                .on_press(move || notice.set(None))
                                .child(
                                    text("Dismiss")
                                        .text_size(px(11.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(move || pal().text_muted),
                                ),
                        )
                },
            ))
            // === BOTTOM COMPOSER DOCK ===
            .child(
                view()
                    .flex_col()
                    .gap(px(8.0))
                    .px(px(16.0))
                    .pt(px(10.0))
                    .pb(px(10.0))
                    .border_t_1()
                    .border_color(move || pal().border)
                    .bg(move || pal().surface)
                    .child(attach::preview_strip(attachments))
                    .child(
                        view()
                            .flex_row()
                            .items_end()
                            .gap(px(10.0))
                            .child(when(
                                || attach::ENABLED,
                                move || attach::image_button("image-button", attachments, notice, 44.0),
                            ))
                            .child(
                                view()
                                    .flex_1()
                                    .rounded(px(10.0))
                                    .border_1()
                                    .border_color(move || {
                                        if answering.get() {
                                            pal().border
                                        } else {
                                            pal().border_strong
                                        }
                                    })
                                    .bg(move || pal().surface_subtle)
                                    .px(px(12.0))
                                    .py(px(6.0))
                                    .child(
                                        input()
                                            .test_id("question-input")
                                            .flex_1()
                                            .min_h(px(30.0))
                                            .max_h(px(120.0))
                                            .multiline(true)
                                            .submit_behavior(SubmitBehavior::Submit)
                                            .value(input_text)
                                            .placeholder(
                                                "Ask a question across selected channels… (Enter to send, /new, /help)",
                                            )
                                            .text_size(px(14.0))
                                            .text_color(move || pal().text_primary)
                                            .on_change(move |val: &str| {
                                                input_text.set(val.to_string());
                                            })
                                            .on_submit(move |val: &str| {
                                                submit_for_input(val.to_string());
                                            }),
                                    ),
                            )
                            .child(
                                view()
                                    .h(px(44.0))
                                    .px(px(22.0))
                                    .rounded(px(10.0))
                                    .items_center()
                                    .justify_center()
                                    .bg(move || {
                                        if answering.get() {
                                            pal().danger
                                        } else {
                                            pal().accent
                                        }
                                    })
                                    .hover(|s| s.opacity(0.9))
                                    .cursor_pointer()
                                    .on_press(move || {
                                        if answering.get() {
                                            backend_stored.with(|b| b.send(BackendCmd::Stop));
                                        } else {
                                            submit_for_btn(input_text.get());
                                        }
                                    })
                                    .child(
                                        text(move || {
                                            if answering.get() { "Stop" } else { "Ask" }
                                        })
                                        .text_size(px(13.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(white()),
                                    ),
                            ),
                    )
                    // === FOOTER HINT BAR ===
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .px(px(2.0))
                            .child(
                                text(move || {
                                    if answering.get() {
                                        "Streaming responses… (Esc or Stop to cancel)".to_string()
                                    } else {
                                        "Enter send · Shift-Enter newline · Ctrl-O solo · Tab switch · ↑↓ history · /new · /help"
                                            .to_string()
                                    }
                                })
                                .text_size(px(11.5))
                                .text_color(move || pal().text_muted),
                            )
                            .child(
                                view()
                                    .px(px(9.0))
                                    .py(px(2.5))
                                    .rounded(px(999.0))
                                    .bg(move || pal().surface_recessed)
                                    .child(
                                        text(move || {
                                            let vis = visible_channels.get();
                                            if solo_mode.get() {
                                                format!(
                                                    "Solo: {}",
                                                    vis.first().map(|c| c.label()).unwrap_or("-")
                                                )
                                            } else {
                                                format!("{} channels active", vis.len())
                                            }
                                        })
                                        .text_size(px(11.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(move || pal().text_secondary),
                                    ),
                            ),
                    ),
            )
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
        history,
        answering,
        notice,
        copied_channel,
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
        let desktop_content = desktop_content.clone();
        let is_mobile_for_m = is_mobile.clone();
        let is_mobile_for_d = is_mobile.clone();
        view()
            .w_full()
            .h_full()
            .flex_col()
            .child(when(is_mobile_for_m, move || {
                render_mobile_app(mobile_props.clone())
            }))
            .child(when(move || !is_mobile_for_d(), move || {
                desktop_content()
            }))
    };

    app_window()
        .id("main")
        .title("pask")
        .default_size(default_window_size())
        .content(content)
}

fn toolbar_btn(
    label: impl Fn() -> String + 'static,
    active: impl Fn() -> bool + Copy + 'static,
    on_click: impl Fn() + 'static,
) -> impl IntoElement {
    view()
        .px(px(10.0))
        .py(px(5.5))
        .rounded(px(7.0))
        .border_1()
        .border_color(move || {
            if active() {
                pal().accent
            } else {
                pal().border_subtle
            }
        })
        .bg(move || {
            if active() {
                pal().accent
            } else {
                pal().surface_subtle
            }
        })
        .hover(|s| s.opacity(0.86))
        .cursor_pointer()
        .on_press(on_click)
        .child(
            text(label)
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || {
                    if active() {
                        rgb(0xffffff)
                    } else {
                        pal().text_secondary
                    }
                }),
        )
}

fn channel_column_view(
    ch: Channel,
    columns: Signal<HashMap<Channel, ChannelColumn>>,
    focused_channel: Signal<Channel>,
    solo_mode: Signal<bool>,
    copied_channel: Signal<Option<Channel>>,
    input_text: Signal<String>,
    backend: Stored<BackendHandle>,
) -> impl IntoElement {
    let is_focused = move || focused_channel.get() == ch;
    let col_state = move || {
        columns
            .get()
            .get(&ch)
            .cloned()
            .unwrap_or_else(|| ChannelColumn::new(ch, LoginState::Guest))
    };

    view()
        .flex_1()
        .min_w(px(230.0))
        .min_h(px(0.0))
        .flex_col()
        .rounded(px(12.0))
        .border_1()
        .border_color(move || {
            if is_focused() {
                pal().accent_border
            } else {
                pal().border
            }
        })
        .bg(move || pal().surface)
        .overflow_hidden()
        .on_press(move || {
            focused_channel.set(ch);
        })
        // === SUBTLE TOP FOCUS ACCENT BAR ===
        .child(
            view()
                .h(px(2.5))
                .bg(move || {
                    if is_focused() {
                        pal().accent
                    } else {
                        pal().surface_subtle
                    }
                }),
        )
        // === COLUMN HEADER ===
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(6.0))
                .px(px(10.0))
                .py(px(8.0))
                .border_b_1()
                .border_color(move || pal().border_subtle)
                .bg(move || pal().surface_subtle)
                // Left: channel name + compact status pill
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap(px(5.0))
                                .px(px(7.0))
                                .py(px(2.5))
                                .rounded(px(6.0))
                                .bg(move || {
                                    if is_focused() {
                                        pal().accent_soft
                                    } else {
                                        pal().surface_recessed
                                    }
                                })
                                .child(
                                    view()
                                        .w(px(6.0))
                                        .h(px(6.0))
                                        .rounded(px(999.0))
                                        .bg(move || pal().login_dot(col_state().login_state)),
                                )
                                .child(
                                    text(ch.label())
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(move || {
                                            if is_focused() {
                                                pal().accent_text
                                            } else {
                                                pal().text_primary
                                            }
                                        }),
                                ),
                        )
                        .child(when(
                            move || col_state().status != ColumnStatus::Idle,
                            move || {
                                view()
                                    .px(px(6.0))
                                    .py(px(2.0))
                                    .rounded(px(999.0))
                                    .bg(move || pal().status_bg(col_state().status))
                                    .child(
                                        text(move || col_state().status_badge())
                                            .text_size(px(10.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(move || {
                                                pal().status_text(col_state().status)
                                            }),
                                    )
                            },
                        )),
                )
                // Right: card actions
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(4.0))
                        .child(when(
                            move || col_state().login_state == LoginState::NeedsLogin,
                            move || {
                                view()
                                    .px(px(7.0))
                                    .py(px(3.0))
                                    .rounded(px(6.0))
                                    .bg(move || pal().danger)
                                    .hover(|s| s.opacity(0.88))
                                    .cursor_pointer()
                                    .on_press(move || {
                                        backend.with(|b| b.send(BackendCmd::Login(ch)));
                                    })
                                    .child(
                                        text("Login")
                                            .text_size(px(11.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(white()),
                                    )
                            },
                        ))
                        .child(when(
                            move || col_state().latest_markdown().is_some(),
                            move || {
                                let is_copied = move || copied_channel.get() == Some(ch);
                                view()
                                    .px(px(7.0))
                                    .py(px(3.0))
                                    .rounded(px(6.0))
                                    .border_1()
                                    .border_color(move || {
                                        if is_copied() {
                                            pal().success
                                        } else {
                                            pal().border
                                        }
                                    })
                                    .bg(move || {
                                        if is_copied() {
                                            pal().success_soft
                                        } else {
                                            pal().surface
                                        }
                                    })
                                    .hover(|s| s.opacity(0.85))
                                    .cursor_pointer()
                                    .on_press(move || {
                                        if let Some(md) = col_state().latest_markdown() {
                                            let text = split_follow_up_prompts(md).0;
                                            spawn(async move {
                                                let _ = set_clipboard_text(&text).await;
                                            });
                                            copied_channel.set(Some(ch));
                                            set_timeout(Duration::from_millis(1500), move || {
                                                if copied_channel.get() == Some(ch) {
                                                    copied_channel.set(None);
                                                }
                                            });
                                        }
                                    })
                                    .child(
                                        text(move || {
                                            if is_copied() { "Copied" } else { "Copy" }
                                        })
                                        .text_size(px(11.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(move || {
                                            if is_copied() {
                                                pal().success
                                            } else {
                                                pal().text_secondary
                                            }
                                        }),
                                    )
                            },
                        ))
                        .child(
                            view()
                                .px(px(7.0))
                                .py(px(3.0))
                                .rounded(px(6.0))
                                .border_1()
                                .border_color(move || pal().border)
                                .bg(move || pal().surface)
                                .hover(|s| s.opacity(0.85))
                                .cursor_pointer()
                                .on_press(move || {
                                    focused_channel.set(ch);
                                    solo_mode.update(|v| *v = !*v);
                                })
                                .child(
                                    text(move || if solo_mode.get() { "All" } else { "Solo" })
                                        .text_size(px(11.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(move || pal().text_secondary),
                                ),
                        ),
                ),
        )
        // === EMPTY STATE (VERTICALLY CENTERED) ===
        .child(when(
            move || col_state().turns.is_empty(),
            move || {
                view()
                    .flex_1()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(10.0))
                    .px(px(24.0))
                    .py(px(32.0))
                    .child(
                        view()
                            .w(px(36.0))
                            .h(px(36.0))
                            .rounded(px(999.0))
                            .items_center()
                            .justify_center()
                            .bg(move || pal().login_soft(col_state().login_state))
                            .child(
                                view()
                                    .w(px(10.0))
                                    .h(px(10.0))
                                    .rounded(px(999.0))
                                    .bg(move || pal().login_dot(col_state().login_state)),
                            ),
                    )
                    .child(
                        text(format!("{} · Ready", ch.label()))
                            .text_size(px(14.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(move || pal().text_primary),
                    )
                    .child(
                        text(move || match col_state().login_state {
                            LoginState::NoLoginNeeded => {
                                "No login required — ask anything below."
                            }
                            LoginState::LoggedIn => "Session ready — multi-turn enabled.",
                            LoginState::Guest => {
                                "Guest mode active (optional login in Logins)."
                            }
                            LoginState::NeedsLogin => {
                                "Login required — click Login above or run pask login."
                            }
                        })
                        .text_size(px(12.5))
                        .text_color(move || pal().text_muted),
                    )
            },
        ))
        // === SCROLLABLE ANSWER BODY ===
        .child(when(
            move || !col_state().turns.is_empty(),
            move || {
                scroll().flex_1().min_h(px(0.0)).child(
                    view()
                        .flex_col()
                        .gap(px(16.0))
                        .px(px(16.0))
                        .py(px(14.0))
                        .child(each(
                            move || col_state().turns,
                            |t| t.id,
                            move |turn_sig, _| {
                                let is_streaming =
                                    move || col_state().status == ColumnStatus::Answering;
                                view()
                                    .flex_col()
                                    .gap(px(10.0))
                                    // Question header band
                                    .child(
                                        view()
                                            .flex_col()
                                            .gap(px(6.0))
                                            .px(px(12.0))
                                            .py(px(8.0))
                                            .rounded(px(8.0))
                                            .border_1()
                                            .border_color(move || pal().border_subtle)
                                            .bg(move || pal().surface_recessed)
                                            .child(when(
                                                move || !turn_sig.get().images.is_empty(),
                                                move || attach::sent_images(turn_sig.get().images, 72.0),
                                            ))
                                            .child(
                                                text_view()
                                                    .markdown(move || {
                                                        Some(SharedString::from(question_markdown(
                                                            &turn_sig.get().question,
                                                        )))
                                                    })
                                                    .text_size(px(13.0))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(move || pal().text_primary),
                                            ),
                                    )
                                    // Markdown answer body
                                    .child(when(
                                        move || {
                                            !split_follow_up_prompts(&turn_sig.get().markdown)
                                                .0
                                                .is_empty()
                                        },
                                        move || {
                                            text_view()
                                                .markdown(move || {
                                                    let (body, _) = split_follow_up_prompts(
                                                        &turn_sig.get().markdown,
                                                    );
                                                    Some(SharedString::from(body))
                                                })
                                                .options(move || MarkdownOptions {
                                                    streaming: is_streaming(),
                                                    ..Default::default()
                                                })
                                                .selectable(true)
                                                .links(TextViewLinks::Open)
                                        },
                                    ))
                                    // Waiting placeholder while answering with no text yet
                                    .child(when(
                                        move || {
                                            turn_sig.get().markdown.is_empty()
                                                && turn_sig.get().error.is_none()
                                                && is_streaming()
                                        },
                                        move || {
                                            view()
                                                .px(px(10.0))
                                                .py(px(6.0))
                                                .rounded(px(8.0))
                                                .bg(move || pal().accent_soft)
                                                .child(
                                                    text("Thinking…")
                                                        .text_size(px(12.5))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(move || pal().accent_text),
                                                )
                                        },
                                    ))
                                    // Error box
                                    .child(when(
                                        move || turn_sig.get().error.is_some(),
                                        move || {
                                            view()
                                                .px(px(12.0))
                                                .py(px(9.0))
                                                .rounded(px(8.0))
                                                .border_1()
                                                .border_color(move || pal().danger_border)
                                                .bg(move || pal().danger_soft)
                                                .child(
                                                    text(move || {
                                                        turn_sig
                                                            .get()
                                                            .error
                                                            .unwrap_or_default()
                                                    })
                                                    .text_size(px(12.5))
                                                    .text_color(move || pal().danger),
                                                )
                                        },
                                    ))
                                    // Clickable related follow-up prompt chips
                                    .child(when(
                                        move || {
                                            let t = turn_sig.get();
                                            !merge_related(
                                                &t.related,
                                                split_follow_up_prompts(&t.markdown).1,
                                            )
                                            .is_empty()
                                        },
                                        move || {
                                            view()
                                                .flex_col()
                                                .gap(px(6.0))
                                                .pt(px(10.0))
                                                .border_t_1()
                                                .border_color(move || pal().border_subtle)
                                                .child(
                                                    text("相关问题")
                                                        .text_size(px(11.0))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(move || pal().text_muted),
                                                )
                                                .child(
                                                    view().flex_row().flex_wrap().gap(px(6.0)).child(
                                                        each(
                                                            move || {
                                                                let t = turn_sig.get();
                                                                merge_related(
                                                                    &t.related,
                                                                    split_follow_up_prompts(
                                                                        &t.markdown,
                                                                    )
                                                                    .1,
                                                                )
                                                            },
                                                            |s| s.clone(),
                                                            move |prompt_sig, _| {
                                                                view()
                                                                    .px(px(10.0))
                                                                    .py(px(4.5))
                                                                    .rounded(px(999.0))
                                                                    .border_1()
                                                                    .border_color(move || {
                                                                        pal().border_subtle
                                                                    })
                                                                    .bg(move || {
                                                                        pal().surface_recessed
                                                                    })
                                                                    .hover(|s| s.opacity(0.82))
                                                                    .cursor_pointer()
                                                                    .on_press(move || {
                                                                        input_text.set(
                                                                            prompt_sig.get(),
                                                                        );
                                                                    })
                                                                    .child(
                                                                        text(move || {
                                                                            prompt_sig.get()
                                                                        })
                                                                        .text_size(px(11.5))
                                                                        .text_color(move || {
                                                                            pal().text_secondary
                                                                        }),
                                                                    )
                                                            },
                                                        ),
                                                    ),
                                                )
                                        },
                                    ))
                            },
                        )),
                )
            },
        ))
}
