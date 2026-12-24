//! Native desktop GUI for `pask`, built with Native Shell (NSH).
//!
//! Layout mirrors the `pask` TUI:
//! - Top bar with channel toggles (with login status dots) and actions (Solo, New, History, Login, Theme)
//! - Side-by-side channel columns with focus highlight, streaming status/timing, and Markdown rendering
//! - Bottom input bar for questions, follow-ups, and slash commands (/new, /solo, /help)

pub mod backend;
pub mod state;

use std::collections::HashMap;
use std::time::{Duration, Instant};

use nsh_base::text_view::{MarkdownOptions, TextViewLinks, text_view};
use nsh_base::{input, theme};
use nsh_core::element::desktop::window as app_window;
use nsh_core::prelude::*;
use pask_cli::{Channel, LoginState, config};

use backend::{BackendCmd, BackendEvent, BackendHandle, spawn_backend};
use state::{
    ChannelColumn, ColumnStatus, ThemeMode, TurnEntry, cycle_focus, login_state_label,
    merge_related, question_markdown, split_follow_up_prompts, toggle_channel,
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
    vec![Channel::Qq, Channel::Metaso, Channel::Glm, Channel::Doubao]
}

fn login_dot_color(state: LoginState) -> Rgba {
    match state {
        LoginState::NoLoginNeeded | LoginState::LoggedIn => rgb(0x16a34a),
        LoginState::Guest => rgb(0xd97706),
        LoginState::NeedsLogin => rgb(0xdc2626),
    }
}

fn status_color(status: ColumnStatus) -> Rgba {
    match status {
        ColumnStatus::Done => rgb(0x16a34a),
        ColumnStatus::Answering => rgb(0x2563eb),
        ColumnStatus::Error => rgb(0xdc2626),
        ColumnStatus::Stopped => rgb(0xd97706),
        ColumnStatus::Idle => rgb(0x6b7280),
    }
}

fn focus_accent() -> Rgba {
    rgb(0x2563eb)
}

#[component]
pub fn App() -> impl IntoElement {
    let (backend, mut ev_rx) = spawn_backend();
    let backend_stored = stored(backend.clone());

    let initial_selected = default_channels();
    let initial_focus = initial_selected.first().copied().unwrap_or(Channel::Qq);

    let selected_channels: Signal<Vec<Channel>> = signal(initial_selected);
    let focused_channel: Signal<Channel> = signal(initial_focus);
    let solo_mode: Signal<bool> = signal(false);
    let theme_mode: Signal<ThemeMode> = signal(ThemeMode::System);
    let show_login_panel: Signal<bool> = signal(false);
    let show_history_panel: Signal<bool> = signal(false);

    let input_text: Signal<String> = signal(String::new());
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

            let next_id = turn_counter.get() + 1;
            turn_counter.set(next_id);
            let now = Instant::now();
            turn_started.set(Some(now));
            answering.set(true);
            notice.set(None);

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
                        });
                    }
                }
            });

            backend.send(BackendCmd::Ask {
                question: q,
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
        if answering.get() {
            backend_stored.with(|b| b.send(BackendCmd::Stop));
        } else {
            show_login_panel.set(false);
            show_history_panel.set(false);
        }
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

    let content = move || {
        let submit_for_input = submit_question.clone();
        let submit_for_btn = submit_question.clone();
        let do_reset_btn = do_reset.clone();

        view()
            .flex_1()
            .flex_col()
            .bg(move || theme().background)
            .text_color(move || theme().foreground)
            // === TOP TOOLBAR ===
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px(px(12.0))
                    .py(px(8.0))
                    .gap(px(10.0))
                    .border_b_1()
                    .border_color(move || theme().border)
                    .bg(move || theme().card)
                    // Left: brand + channel selector pills
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .flex_wrap()
                            .gap(px(6.0))
                            .flex_1()
                            .child(
                                text("pask")
                                    .text_size(px(16.0))
                                    .font_weight(FontWeight::BOLD)
                                    .mr(px(6.0))
                                    .text_color(move || theme().foreground),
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
                                    .gap(px(5.0))
                                    .px(px(10.0))
                                    .py(px(4.0))
                                    .rounded(px(999.0))
                                    .border_1()
                                    .border_color(move || {
                                        if is_selected() {
                                            focus_accent().into()
                                        } else {
                                            theme().border
                                        }
                                    })
                                    .bg(move || {
                                        if is_selected() {
                                            if dark() {
                                                rgba(0x2563eb33).into()
                                            } else {
                                                rgb(0xeff6ff).into()
                                            }
                                        } else {
                                            theme().background
                                        }
                                    })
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
                                            .w(px(7.0))
                                            .h(px(7.0))
                                            .rounded(px(999.0))
                                            .bg(move || login_dot_color(login_st())),
                                    )
                                    .child(
                                        text(ch.label())
                                            .text_size(px(12.5))
                                            .text_color(move || {
                                                if is_selected() {
                                                    if dark() {
                                                        rgb(0x93c5fd).into()
                                                    } else {
                                                        rgb(0x1d4ed8).into()
                                                    }
                                                } else {
                                                    theme().muted_foreground
                                                }
                                            }),
                                    )
                            })),
                    )
                    // Right: toolbar actions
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
                        .gap(px(6.0))
                        .px(px(14.0))
                        .py(px(10.0))
                        .border_b_1()
                        .border_color(move || theme().border)
                        .bg(move || theme().muted)
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .child(
                                    text("Channel Login Status (opens browser via pask login)")
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(move || theme().foreground),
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
                                                .px(px(10.0))
                                                .py(px(6.0))
                                                .rounded(px(8.0))
                                                .border_1()
                                                .border_color(move || theme().border)
                                                .bg(move || theme().card)
                                                .child(
                                                    view()
                                                        .w(px(8.0))
                                                        .h(px(8.0))
                                                        .rounded(px(999.0))
                                                        .bg(move || login_dot_color(st())),
                                                )
                                                .child(
                                                    text(ch.label())
                                                        .text_size(px(12.5))
                                                        .font_weight(FontWeight::BOLD),
                                                )
                                                .child(
                                                    text(move || login_state_label(st()))
                                                        .text_size(px(11.5))
                                                        .text_color(move || theme().muted_foreground),
                                                )
                                                .child(
                                                    view()
                                                        .px(px(8.0))
                                                        .py(px(3.0))
                                                        .rounded(px(6.0))
                                                        .bg(move || focus_accent())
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
                                                                if busy() { "Logging in…" } else { "Login" }
                                                            })
                                                            .text_size(px(11.5))
                                                            .text_color(white()),
                                                        ),
                                                )
                                                .child(when(
                                                    move || st() == LoginState::LoggedIn,
                                                    move || {
                                                        view()
                                                            .px(px(8.0))
                                                            .py(px(3.0))
                                                            .rounded(px(6.0))
                                                            .border_1()
                                                            .border_color(move || theme().border)
                                                            .cursor_pointer()
                                                            .on_press(move || {
                                                                backend_stored.with(|b| {
                                                                    b.send(BackendCmd::Logout(ch))
                                                                });
                                                            })
                                                            .child(
                                                                text("Logout")
                                                                    .text_size(px(11.5))
                                                                    .text_color(move || {
                                                                        theme().muted_foreground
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
                        .gap(px(6.0))
                        .px(px(14.0))
                        .py(px(10.0))
                        .border_b_1()
                        .border_color(move || theme().border)
                        .bg(move || theme().muted)
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .child(
                                    text("Recent Questions (click to reuse)")
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::BOLD),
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
                                    .text_size(px(12.0))
                                    .text_color(move || theme().muted_foreground)
                            },
                        ))
                        .child(
                            view().flex_row().flex_wrap().gap(px(6.0)).child(each(
                                move || history.get(),
                                |q| q.clone(),
                                move |q_sig, _| {
                                    view()
                                        .px(px(10.0))
                                        .py(px(4.0))
                                        .rounded(px(6.0))
                                        .border_1()
                                        .border_color(move || theme().border)
                                        .bg(move || theme().card)
                                        .cursor_pointer()
                                        .on_press(move || {
                                            input_text.set(q_sig.get());
                                            show_history_panel.set(false);
                                        })
                                        .child(
                                            text(move || q_sig.get())
                                                .text_size(px(12.0))
                                                .text_color(move || theme().foreground),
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
                    .gap(px(8.0))
                    .p(px(8.0))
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
                        .px(px(12.0))
                        .py(px(4.0))
                        .bg(move || theme().muted)
                        .border_t_1()
                        .border_color(move || theme().border)
                        .child(
                            text(move || notice.get().unwrap_or_default())
                                .text_size(px(12.0))
                                .text_color(move || theme().foreground),
                        )
                        .child(
                            view()
                                .cursor_pointer()
                                .on_press(move || notice.set(None))
                                .child(
                                    text("Dismiss")
                                        .text_size(px(11.5))
                                        .text_color(move || theme().muted_foreground),
                                ),
                        )
                },
            ))
            // === BOTTOM INPUT BAR ===
            .child(
                view()
                    .flex_col()
                    .gap(px(4.0))
                    .px(px(10.0))
                    .pt(px(6.0))
                    .pb(px(8.0))
                    .border_t_1()
                    .border_color(move || theme().border)
                    .bg(move || theme().card)
                    .child(
                        view()
                            .flex_row()
                            .items_end()
                            .gap(px(8.0))
                            .child(
                                view()
                                    .flex_1()
                                    .rounded(px(8.0))
                                    .border_1()
                                    .border_color(move || {
                                        if answering.get() {
                                            theme().border
                                        } else {
                                            focus_accent().into()
                                        }
                                    })
                                    .bg(move || theme().background)
                                    .px(px(10.0))
                                    .py(px(6.0))
                                    .child(
                                        input()
                                            .test_id("question-input")
                                            .flex_1()
                                            .min_h(px(34.0))
                                            .max_h(px(120.0))
                                            .multiline(true)
                                            .submit_behavior(SubmitBehavior::Submit)
                                            .value(input_text)
                                            .placeholder(
                                                "Ask a question across selected channels… (Enter to send, /new, /help)",
                                            )
                                            .text_size(px(14.0))
                                            .text_color(move || theme().foreground)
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
                                    .px(px(16.0))
                                    .py(px(10.0))
                                    .rounded(px(8.0))
                                    .bg(move || {
                                        if answering.get() {
                                            rgb(0xdc2626)
                                        } else {
                                            focus_accent()
                                        }
                                    })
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
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(white()),
                                    ),
                            ),
                    )
                    // === FOOTER HINT BAR (MATCHING TUI) ===
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .px(px(2.0))
                            .child(
                                text(move || {
                                    if answering.get() {
                                        "answering… (Esc or Stop to cancel)".to_string()
                                    } else {
                                        "Enter send · Shift-Enter newline · Ctrl-O solo · Tab switch · ↑↓ history · /new · /help"
                                            .to_string()
                                    }
                                })
                                .text_size(px(11.5))
                                .text_color(move || theme().muted_foreground),
                            )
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
                                .text_color(move || theme().muted_foreground),
                            ),
                    ),
            )
    };

    app_window()
        .id("main")
        .title("pask")
        .default_size(size(px(1280.0), px(800.0)))
        .content(content)
}

fn toolbar_btn(
    label: impl Fn() -> String + 'static,
    active: impl Fn() -> bool + Copy + 'static,
    on_click: impl Fn() + 'static,
) -> impl IntoElement {
    view()
        .px(px(10.0))
        .py(px(5.0))
        .rounded(px(6.0))
        .border_1()
        .border_color(move || {
            if active() {
                focus_accent().into()
            } else {
                theme().border
            }
        })
        .bg(move || {
            if active() {
                focus_accent().into()
            } else {
                theme().background
            }
        })
        .cursor_pointer()
        .on_press(on_click)
        .child(
            text(label)
                .text_size(px(12.0))
                .text_color(move || {
                    if active() {
                        white().into()
                    } else {
                        theme().foreground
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
        .min_w(px(220.0))
        .min_h(px(0.0))
        .flex_col()
        .rounded(px(8.0))
        .border_1()
        .border_color(move || {
            if is_focused() {
                focus_accent().into()
            } else {
                theme().border
            }
        })
        .bg(move || theme().card)
        .overflow_hidden()
        .on_press(move || {
            focused_channel.set(ch);
        })
        // === COLUMN HEADER ===
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(10.0))
                .py(px(7.0))
                .border_b_1()
                .border_color(move || theme().border)
                .bg(move || theme().background)
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            view()
                                .px(px(7.0))
                                .py(px(2.0))
                                .rounded(px(4.0))
                                .bg(move || {
                                    if is_focused() {
                                        focus_accent().into()
                                    } else {
                                        theme().muted
                                    }
                                })
                                .child(
                                    text(ch.label())
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(move || {
                                            if is_focused() {
                                                white().into()
                                            } else {
                                                theme().foreground
                                            }
                                        }),
                                ),
                        )
                        .child(
                            text(move || col_state().status_badge())
                                .text_size(px(11.5))
                                .text_color(move || status_color(col_state().status)),
                        ),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(when(
                            move || col_state().login_state == LoginState::NeedsLogin,
                            move || {
                                view()
                                    .px(px(6.0))
                                    .py(px(2.0))
                                    .rounded(px(4.0))
                                    .bg(rgb(0xdc2626))
                                    .cursor_pointer()
                                    .on_press(move || {
                                        backend.with(|b| b.send(BackendCmd::Login(ch)));
                                    })
                                    .child(text("Login").text_size(px(11.0)).text_color(white()))
                            },
                        ))
                        .child(when(
                            move || col_state().latest_markdown().is_some(),
                            move || {
                                view()
                                    .px(px(6.0))
                                    .py(px(2.0))
                                    .rounded(px(4.0))
                                    .border_1()
                                    .border_color(move || theme().border)
                                    .cursor_pointer()
                                    .on_press(move || {
                                        if let Some(md) = col_state().latest_markdown() {
                                            let text = split_follow_up_prompts(md).0;
                                            spawn(async move { let _ = set_clipboard_text(&text).await; });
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
                                            if copied_channel.get() == Some(ch) {
                                                "Copied"
                                            } else {
                                                "Copy"
                                            }
                                        })
                                        .text_size(px(11.0))
                                        .text_color(move || theme().muted_foreground),
                                    )
                            },
                        ))
                        .child(
                            view()
                                .px(px(6.0))
                                .py(px(2.0))
                                .rounded(px(4.0))
                                .border_1()
                                .border_color(move || theme().border)
                                .cursor_pointer()
                                .on_press(move || {
                                    focused_channel.set(ch);
                                    solo_mode.update(|v| *v = !*v);
                                })
                                .child(
                                    text(move || if solo_mode.get() { "All" } else { "Solo" })
                                        .text_size(px(11.0))
                                        .text_color(move || theme().muted_foreground),
                                ),
                        ),
                ),
        )
        // === SCROLLABLE ANSWER BODY ===
        .child(
            scroll()
                .flex_1()
                .min_h(px(0.0))
                .child(
                    view()
                        .flex_col()
                        .gap(px(12.0))
                        .p(px(12.0))
                        .child(when(
                            move || col_state().turns.is_empty(),
                            move || {
                                view()
                                    .flex_col()
                                    .gap(px(6.0))
                                    .py(px(24.0))
                                    .items_center()
                                    .child(
                                        text(format!("{} · Ready", ch.label()))
                                            .text_size(px(14.0))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(move || theme().muted_foreground),
                                    )
                                    .child(
                                        text(move || {
                                            match col_state().login_state {
                                                LoginState::NoLoginNeeded => {
                                                    "No login required — ask anything below."
                                                }
                                                LoginState::LoggedIn => {
                                                    "Session ready — multi-turn enabled."
                                                }
                                                LoginState::Guest => {
                                                    "Guest mode active (optional login in Logins)."
                                                }
                                                LoginState::NeedsLogin => {
                                                    "Login required — click Login above or run pask login."
                                                }
                                            }
                                        })
                                        .text_size(px(12.0))
                                        .text_color(move || theme().muted_foreground),
                                    )
                            },
                        ))
                        .child(each(
                            move || col_state().turns,
                            |t| t.id,
                            move |turn_sig, _| {
                                let is_streaming = move || col_state().status == ColumnStatus::Answering;
                                view()
                                    .flex_col()
                                    .gap(px(8.0))
                                    // Question band across the column (matching TUI)
                                    .child(
                                        view()
                                            .px(px(10.0))
                                            .py(px(6.0))
                                            .rounded(px(6.0))
                                            .bg(move || theme().muted)
                                            .child(
                                                // Inline Markdown, so `code` and **bold** in the
                                                // question render instead of showing their markers.
                                                text_view()
                                                    .markdown(move || {
                                                        Some(SharedString::from(question_markdown(
                                                            &turn_sig.get().question,
                                                        )))
                                                    })
                                                    .text_size(px(13.0))
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(move || theme().foreground),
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
                                                    let (body, _) =
                                                        split_follow_up_prompts(&turn_sig.get().markdown);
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
                                            text("Thinking…")
                                                .text_size(px(12.5))
                                                .text_color(move || theme().muted_foreground)
                                        },
                                    ))
                                    // Error box
                                    .child(when(
                                        move || turn_sig.get().error.is_some(),
                                        move || {
                                            view()
                                                .px(px(10.0))
                                                .py(px(8.0))
                                                .rounded(px(6.0))
                                                .border_1()
                                                .border_color(rgb(0xdc2626))
                                                .bg(move || {
                                                    if dark() {
                                                        rgba(0xdc262626)
                                                    } else {
                                                        rgb(0xfef2f2)
                                                    }
                                                })
                                                .child(
                                                    text(move || {
                                                        turn_sig
                                                            .get()
                                                            .error
                                                            .unwrap_or_default()
                                                    })
                                                    .text_size(px(12.5))
                                                    .text_color(rgb(0xdc2626)),
                                                )
                                        },
                                    ))
                                    // Related follow-ups
                                    .child(when(
                                        move || {
                                            let t = turn_sig.get();
                                            !merge_related(&t.related, split_follow_up_prompts(&t.markdown).1)
                                                .is_empty()
                                        },
                                        move || {
                                            view()
                                                .pt(px(4.0))
                                                .border_t_1()
                                                .border_color(move || theme().border)
                                                .child(
                                                    text(move || {
                                                            let t = turn_sig.get();
                                                            format!(
                                                                "相关问题: {}",
                                                                merge_related(
                                                                    &t.related,
                                                                    split_follow_up_prompts(&t.markdown).1
                                                                )
                                                                .join(" · ")
                                                            )
                                                    })
                                                    .text_size(px(11.5))
                                                    .text_color(move || theme().muted_foreground),
                                                )
                                        },
                                    ))
                            },
                        )),
                ),
        )
}
