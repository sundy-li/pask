//! Mobile / Android responsive UI for `pask-gui`, inspired by 群问 (qun-wen.com)
//! Android multi-AI UX and built on the shared `Palette` semantic design tokens.
//!
//! Layout structure:
//! - Safe-area-aware compact top bar: brand, selected-channels selector pill (`N 个渠道 ▾`),
//!   and quick actions (新对话 / 历史 / 账号 / Theme)
//! - Optional collapsible sheets for multi-channel selection, history, and login status
//! - Touch-friendly horizontal channel answer tabs (`对比` overview + each active channel
//!   with live status dot and elapsed timing)
//! - Full-width mobile reading area (right-aligned question bubble, elevated Markdown answer
//!   card, clickable `相关问题` follow-up chips, or stacked `对比` comparison cards)
//! - Ergonomic bottom multi-AI composer dock with >= 44px touch targets and keyboard/safe-area
//!   inset awareness

use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use nsh_base::input;
use nsh_base::text_view::{MarkdownOptions, TextViewLinks, text_view};
use nsh_core::platform::Os;
use nsh_core::prelude::*;
use pask_cli::{Channel, LoginState};

use crate::backend::{BackendCmd, BackendHandle};
use crate::palette::Palette;
use crate::state::{
    ChannelColumn, ColumnStatus, MobileTab, ThemeMode, format_secs, login_state_label,
    merge_related, mobile_theme_label, question_markdown, split_follow_up_prompts, toggle_channel,
};

fn pal() -> Palette {
    Palette::for_dark(dark())
}

#[derive(Clone)]
pub struct MobileAppProps {
    pub selected_channels: Signal<Vec<Channel>>,
    pub focused_channel: Signal<Channel>,
    pub active_tab: Signal<MobileTab>,
    pub theme_mode: Signal<ThemeMode>,
    pub show_channel_picker: Signal<bool>,
    pub show_login_panel: Signal<bool>,
    pub show_history_panel: Signal<bool>,
    pub input_text: Signal<String>,
    pub history: Signal<Vec<String>>,
    pub answering: Signal<bool>,
    pub notice: Signal<Option<String>>,
    pub copied_channel: Signal<Option<Channel>>,
    pub logging_in_channel: Signal<Option<Channel>>,
    pub columns: Signal<HashMap<Channel, ChannelColumn>>,
    pub backend_stored: Stored<BackendHandle>,
    pub submit_question: Rc<dyn Fn(String)>,
    pub do_reset: Rc<dyn Fn()>,
}

pub fn render_mobile_app(p: MobileAppProps) -> impl IntoElement {
    let selected_channels = p.selected_channels;
    let focused_channel = p.focused_channel;
    let active_tab = p.active_tab;
    let theme_mode = p.theme_mode;
    // The channel picker signal now drives the unified Settings sheet.
    let show_settings = p.show_channel_picker;
    let _ = (p.show_login_panel, p.show_history_panel);
    let input_text = p.input_text;
    let history = p.history;
    let answering = p.answering;
    let notice = p.notice;
    let copied_channel = p.copied_channel;
    let logging_in_channel = p.logging_in_channel;
    let columns = p.columns;
    let backend_stored = p.backend_stored;
    let submit_for_input = p.submit_question.clone();
    let submit_for_btn = p.submit_question.clone();
    let do_reset_settings = p.do_reset.clone();

    let is_android = cfg!(target_os = "android") || os() == Os::Android;

    view()
        .w_full()
        .h_full()
        .flex_col()
        .bg(move || pal().canvas)
        // Top safe-area spacer for Android status bar / cutout
        .child(
            view()
                .h(move || safe_area().top)
                .bg(move || pal().surface),
        )
        // === SINGLE COMPACT TOP BAR: channel tabs (scrollable) + Settings ===
        .child(
            view()
                .flex_row()
                .items_center()
                .border_b_1()
                .border_color(move || pal().border)
                .bg(move || pal().surface)
                // Left: horizontally scrollable channel switcher pills
                .child(
                    scroll()
                        .horizontal()
                        .flex_1()
                        .min_w(px(0.0))
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap(px(5.0))
                                .pl(px(8.0))
                                .pr(px(6.0))
                                .py(px(5.0))
                                // First tab: Compare / Overview all selected channels
                                .child({
                                    let is_compare = move || active_tab.get() == MobileTab::Compare;
                                    view()
                                        .test_id("mobile-tab-compare")
                                        .flex_row()
                                        .items_center()
                                        .gap(px(4.0))
                                        .px(px(9.0))
                                        .py(px(4.0))
                                        .rounded(px(999.0))
                                        .border_1()
                                        .border_color(move || {
                                            if is_compare() {
                                                pal().accent_border
                                            } else {
                                                pal().border_subtle
                                            }
                                        })
                                        .bg(move || {
                                            if is_compare() {
                                                pal().accent_soft
                                            } else {
                                                pal().surface_subtle
                                            }
                                        })
                                        .cursor_pointer()
                                        .on_press(move || {
                                            active_tab.set(MobileTab::Compare);
                                        })
                                        .child(
                                            text("对比")
                                                .text_size(px(12.0))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(move || {
                                                    if is_compare() {
                                                        pal().accent_text
                                                    } else {
                                                        pal().text_secondary
                                                    }
                                                }),
                                        )
                                })
                                // One tab per selected channel with live status dot & timing
                                .child(each(
                                    move || selected_channels.get(),
                                    |ch| ch.id(),
                                    move |ch_sig, _| {
                                        let ch = ch_sig.get();
                                        let is_active =
                                            move || active_tab.get() == MobileTab::Channel(ch);
                                        let col_st = move || {
                                            columns
                                                .get()
                                                .get(&ch)
                                                .cloned()
                                                .unwrap_or_else(|| {
                                                    ChannelColumn::new(ch, LoginState::Guest)
                                                })
                                        };
                                        view()
                                            .flex_row()
                                            .items_center()
                                            .gap(px(5.0))
                                            .px(px(9.0))
                                            .py(px(4.0))
                                            .rounded(px(999.0))
                                            .border_1()
                                            .border_color(move || {
                                                if is_active() {
                                                    pal().accent_border
                                                } else {
                                                    pal().border_subtle
                                                }
                                            })
                                            .bg(move || {
                                                if is_active() {
                                                    pal().accent_soft
                                                } else {
                                                    pal().surface_subtle
                                                }
                                            })
                                            .cursor_pointer()
                                            .on_press(move || {
                                                focused_channel.set(ch);
                                                active_tab.set(MobileTab::Channel(ch));
                                            })
                                            // Live answer status dot
                                            .child(
                                                view()
                                                    .w(px(6.0))
                                                    .h(px(6.0))
                                                    .rounded(px(999.0))
                                                    .bg(move || {
                                                        let c = col_st();
                                                        match c.status {
                                                            ColumnStatus::Answering => pal().accent,
                                                            ColumnStatus::Done => pal().success_dot,
                                                            ColumnStatus::Error => pal().danger_dot,
                                                            ColumnStatus::Stopped => pal().warning_dot,
                                                            ColumnStatus::Idle => {
                                                                pal().login_dot(c.login_state)
                                                            }
                                                        }
                                                    }),
                                            )
                                            .child(
                                                text(ch.label())
                                                    .text_size(px(12.0))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(move || {
                                                        if is_active() {
                                                            pal().accent_text
                                                        } else {
                                                            pal().text_primary
                                                        }
                                                    }),
                                            )
                                            .child(when(
                                                move || col_st().status != ColumnStatus::Idle,
                                                move || {
                                                    text(move || {
                                                        let c = col_st();
                                                        match c.status {
                                                            ColumnStatus::Done => {
                                                                format!(
                                                                    "{} ✓",
                                                                    format_secs(c.total_ms)
                                                                )
                                                            }
                                                            ColumnStatus::Answering => {
                                                                format_secs(c.total_ms)
                                                            }
                                                            ColumnStatus::Error => "!".to_string(),
                                                            ColumnStatus::Stopped => "停".to_string(),
                                                            ColumnStatus::Idle => String::new(),
                                                        }
                                                    })
                                                    .text_size(px(10.5))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(move || {
                                                        pal().status_text(col_st().status)
                                                    })
                                                },
                                            ))
                                    },
                                )),
                        ),
                )
                // Right: pinned Settings button, separated by a hairline
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .flex_shrink_0()
                        .pl(px(6.0))
                        .pr(px(8.0))
                        .py(px(4.0))
                        .border_l_1()
                        .border_color(move || pal().border_subtle)
                        .child(
                            view()
                                .test_id("mobile-settings-btn")
                                .flex_row()
                                .items_center()
                                .justify_center()
                                .gap(px(4.0))
                                .h(px(32.0))
                                .min_w(px(44.0))
                                .px(px(9.0))
                                .rounded(px(8.0))
                                .border_1()
                                .border_color(move || {
                                    if show_settings.get() {
                                        pal().accent_border
                                    } else {
                                        pal().border_subtle
                                    }
                                })
                                .bg(move || {
                                    if show_settings.get() {
                                        pal().accent_soft
                                    } else {
                                        pal().surface_subtle
                                    }
                                })
                                .cursor_pointer()
                                .on_press(move || {
                                    let next = !show_settings.get();
                                    show_settings.set(next);
                                    if next {
                                        backend_stored.with(|b| b.send(BackendCmd::RefreshLogin));
                                    }
                                })
                                .child(
                                    text("⚙")
                                        .text_size(px(13.0))
                                        .text_color(move || {
                                            if show_settings.get() {
                                                pal().accent_text
                                            } else {
                                                pal().text_secondary
                                            }
                                        }),
                                )
                                .child(
                                    text("设置")
                                        .text_size(px(12.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(move || {
                                            if show_settings.get() {
                                                pal().accent_text
                                            } else {
                                                pal().text_secondary
                                            }
                                        }),
                                ),
                        ),
                ),
        )
        // === UNIFIED SETTINGS SHEET ===
        .child(when(
            move || show_settings.get(),
            {
            let do_reset_settings = do_reset_settings.clone();
            move || {
                let do_reset_settings = do_reset_settings.clone();
                view()
                    .flex_col()
                    .border_b_1()
                    .border_color(move || pal().border)
                    .bg(move || pal().surface_subtle)
                    .child(
                        scroll()
                            .max_h(move || {
                                let h = window().height.0;
                                px(if h > 0.0 { (h * 0.66).max(320.0) } else { 600.0 })
                            })
                            .child(
                                view()
                                    .flex_col()
                                    .gap(px(8.0))
                                    .px(px(10.0))
                                    .py(px(8.0))
                                    // Header
                                    .child(
                                        view()
                                            .flex_row()
                                            .items_center()
                                            .justify_between()
                                            .child(
                                                text("设置")
                                                    .text_size(px(14.0))
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(move || pal().text_primary),
                                            )
                                            .child(
                                                view()
                                                    .test_id("mobile-settings-done")
                                                    .px(px(10.0))
                                                    .py(px(4.0))
                                                    .rounded(px(7.0))
                                                    .border_1()
                                                    .border_color(move || pal().accent_border)
                                                    .bg(move || pal().accent_soft)
                                                    .cursor_pointer()
                                                    .on_press(move || show_settings.set(false))
                                                    .child(
                                                        text("完成")
                                                            .text_size(px(12.0))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(move || pal().accent_text),
                                                    ),
                                            ),
                                    )
                                    // --- 渠道配置 ---
                                    .child(settings_section_title(move || {
                                        format!(
                                            "渠道配置（已选 {} 个，同时群发）",
                                            selected_channels.get().len()
                                        )
                                    }))
                                    .child(
                                        view()
                                            .flex_row()
                                            .flex_wrap()
                                            .gap(px(6.0))
                                            .children(Channel::ALL.iter().copied().map(move |ch| {
                                                let is_sel = move || selected_channels.get().contains(&ch);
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
                                                    .px(px(9.0))
                                                    .py(px(6.0))
                                                    .rounded(px(8.0))
                                                    .border_1()
                                                    .border_color(move || {
                                                        if is_sel() {
                                                            pal().accent_border
                                                        } else {
                                                            pal().border
                                                        }
                                                    })
                                                    .bg(move || {
                                                        if is_sel() {
                                                            pal().accent_soft
                                                        } else {
                                                            pal().surface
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
                                                            if matches!(active_tab.get(), MobileTab::Channel(_)) {
                                                                active_tab.set(MobileTab::Channel(first));
                                                            }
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
                                                        text(move || {
                                                            if is_sel() {
                                                                format!("✓ {}", ch.label())
                                                            } else {
                                                                ch.label().to_string()
                                                            }
                                                        })
                                                        .text_size(px(12.5))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(move || {
                                                            if is_sel() {
                                                                pal().accent_text
                                                            } else {
                                                                pal().text_secondary
                                                            }
                                                        }),
                                                    )
                                            })),
                                    )
                                    // --- 主题 ---
                                    .child(settings_section_title(|| "主题".to_string()))
                                    .child(
                                        view()
                                            .flex_row()
                                            .gap(px(3.0))
                                            .p(px(3.0))
                                            .rounded(px(9.0))
                                            .bg(move || pal().surface_recessed)
                                            .children(
                                                [ThemeMode::System, ThemeMode::Light, ThemeMode::Dark]
                                                    .into_iter()
                                                    .map(move |mode| {
                                                        let is_active = move || theme_mode.get() == mode;
                                                        view()
                                                            .flex_1()
                                                            .items_center()
                                                            .justify_center()
                                                            .py(px(6.0))
                                                            .rounded(px(7.0))
                                                            .border_1()
                                                            .border_color(move || {
                                                                if is_active() {
                                                                    pal().accent_border
                                                                } else {
                                                                    pal().surface_recessed
                                                                }
                                                            })
                                                            .bg(move || {
                                                                if is_active() {
                                                                    pal().surface
                                                                } else {
                                                                    pal().surface_recessed
                                                                }
                                                            })
                                                            .cursor_pointer()
                                                            .on_press(move || {
                                                                theme_mode.set(mode);
                                                                set_color_scheme(match mode {
                                                                    ThemeMode::System => Appearance::System,
                                                                    ThemeMode::Light => Appearance::Light,
                                                                    ThemeMode::Dark => Appearance::Dark,
                                                                });
                                                            })
                                                            .child(
                                                                text(mobile_theme_label(mode))
                                                                    .text_size(px(12.5))
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .text_color(move || {
                                                                        if is_active() {
                                                                            pal().accent_text
                                                                        } else {
                                                                            pal().text_secondary
                                                                        }
                                                                    }),
                                                            )
                                                    }),
                                            ),
                                    )
                                    // --- 对话与账号 ---
                                    .child(settings_section_title(|| "对话与账号".to_string()))
                                    .child(
                                        view()
                                            .flex_row()
                                            .items_center()
                                            .justify_between()
                                            .px(px(10.0))
                                            .py(px(8.0))
                                            .rounded(px(8.0))
                                            .border_1()
                                            .border_color(move || pal().border)
                                            .bg(move || pal().surface)
                                            .cursor_pointer()
                                            .on_press(move || {
                                                do_reset_settings();
                                                show_settings.set(false);
                                            })
                                            .child(
                                                text("新对话")
                                                    .text_size(px(13.0))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(move || pal().accent_text),
                                            )
                                            .child(
                                                text("清空当前回答，开始新的提问")
                                                    .text_size(px(11.5))
                                                    .text_color(move || pal().text_muted),
                                            ),
                                    )
                                    // History (only when non-empty)
                                    .child(when(
                                        move || !history.get().is_empty(),
                                        move || {
                                            view()
                                                .flex_col()
                                                .gap(px(5.0))
                                                .child(settings_section_title(move || {
                                                    format!("历史记录（{}）", history.get().len())
                                                }))
                                                .child(
                                                    view()
                                                        .flex_col()
                                                        .rounded(px(8.0))
                                                        .border_1()
                                                        .border_color(move || pal().border)
                                                        .bg(move || pal().surface)
                                                        .overflow_hidden()
                                                        .child(each(
                                                            move || {
                                                                history
                                                                    .get()
                                                                    .into_iter()
                                                                    .rev()
                                                                    .take(8)
                                                                    .enumerate()
                                                                    .collect::<Vec<_>>()
                                                            },
                                                            |(idx, _)| *idx,
                                                            move |item, _| {
                                                                view()
                                                                    .test_id("mobile-history-item")
                                                                    .px(px(10.0))
                                                                    .py(px(7.0))
                                                                    .border_b_1()
                                                                    .border_color(move || pal().border_subtle)
                                                                    .cursor_pointer()
                                                                    .on_press(move || {
                                                                        input_text.set(item.get().1);
                                                                        show_settings.set(false);
                                                                    })
                                                                    .child(
                                                                        text(move || item.get().1)
                                                                            .text_size(px(12.5))
                                                                            .text_color(move || pal().text_primary),
                                                                    )
                                                            },
                                                        )),
                                                )
                                        },
                                    ))
                                    // Account status
                                    .child(settings_section_title(|| "账号状态".to_string()))
                                    .child(when(
                                        move || is_android,
                                        move || {
                                            text("元宝、秘塔、智谱、Kimi 可免登录直接使用；其他渠道需已导入登录态。")
                                                .text_size(px(11.0))
                                                .text_color(move || pal().text_muted)
                                        },
                                    ))
                                    .child(
                                        view()
                                            .flex_row()
                                            .flex_wrap()
                                            .gap(px(6.0))
                                            .children(Channel::ALL.iter().copied().map(move |ch| {
                                                let state_fn = move || {
                                                    columns
                                                        .get()
                                                        .get(&ch)
                                                        .map(|c| c.login_state)
                                                        .unwrap_or(LoginState::Guest)
                                                };
                                                let is_logging_in = move || logging_in_channel.get() == Some(ch);
                                                view()
                                                    .flex_row()
                                                    .items_center()
                                                    .gap(px(5.0))
                                                    .px(px(8.0))
                                                    .py(px(4.0))
                                                    .rounded(px(7.0))
                                                    .border_1()
                                                    .border_color(move || pal().border)
                                                    .bg(move || pal().surface)
                                                    .child(
                                                        view()
                                                            .w(px(6.5))
                                                            .h(px(6.5))
                                                            .rounded(px(999.0))
                                                            .bg(move || pal().login_dot(state_fn())),
                                                    )
                                                    .child(
                                                        text(ch.label())
                                                            .text_size(px(12.0))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(move || pal().text_primary),
                                                    )
                                                    .child(
                                                        text(move || {
                                                            if is_logging_in() {
                                                                "登录中…"
                                                            } else {
                                                                login_state_label(state_fn())
                                                            }
                                                        })
                                                        .text_size(px(10.5))
                                                        .text_color(move || pal().text_muted),
                                                    )
                                                    .child(when(
                                                        move || !is_android && ch.requires_login(),
                                                        move || {
                                                            view()
                                                                .px(px(6.0))
                                                                .py(px(2.0))
                                                                .rounded(px(5.0))
                                                                .bg(move || pal().accent_soft)
                                                                .cursor_pointer()
                                                                .on_press(move || {
                                                                    backend_stored
                                                                        .with(|b| b.send(BackendCmd::Login(ch)));
                                                                })
                                                                .child(
                                                                    text("登录")
                                                                        .text_size(px(11.0))
                                                                        .font_weight(FontWeight::MEDIUM)
                                                                        .text_color(move || pal().accent_text),
                                                                )
                                                        },
                                                    ))
                                            })),
                                    ),
                            ),
                    )
            }},
        ))

        // === FULL-WIDTH MOBILE READING AREA ===
        .child(
            view()
                .flex_1()
                .min_h(px(0.0))
                .flex_col()
                .child(when(
                    move || {
                        let sel = selected_channels.get();
                        let map = columns.get();
                        sel.iter()
                            .all(|ch| map.get(ch).map(|c| c.turns.is_empty()).unwrap_or(true))
                    },
                    move || {
                        mobile_empty_state(
                            selected_channels,
                            columns,
                            input_text,
                            show_settings,
                        )
                    },
                ))
                .child(when(
                    move || {
                        let sel = selected_channels.get();
                        let map = columns.get();
                        let has_turns = sel
                            .iter()
                            .any(|ch| map.get(ch).map(|c| !c.turns.is_empty()).unwrap_or(false));
                        has_turns && active_tab.get() == MobileTab::Compare
                    },
                    move || {
                        mobile_compare_view(
                            selected_channels,
                            columns,
                            copied_channel,
                            focused_channel,
                            active_tab,
                        )
                    },
                ))
                .child(when(
                    move || {
                        let sel = selected_channels.get();
                        let map = columns.get();
                        let has_turns = sel
                            .iter()
                            .any(|ch| map.get(ch).map(|c| !c.turns.is_empty()).unwrap_or(false));
                        has_turns && matches!(active_tab.get(), MobileTab::Channel(_))
                    },
                    move || {
                        mobile_single_channel_view(
                            active_tab,
                            selected_channels,
                            columns,
                            copied_channel,
                            input_text,
                        )
                    },
                )),
        )
        // === OPTIONAL NOTICE BANNER ===
        .child(when(
            move || notice.get().is_some(),
            move || {
                view()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .px(px(14.0))
                    .py(px(7.0))
                    .bg(move || pal().surface_subtle)
                    .border_t_1()
                    .border_color(move || pal().border)
                    .child(
                        text(move || notice.get().unwrap_or_default())
                            .flex_1()
                            .text_size(px(12.0))
                            .text_color(move || pal().text_secondary),
                    )
                    .child(
                        view()
                            .px(px(8.0))
                            .py(px(4.0))
                            .rounded(px(6.0))
                            .cursor_pointer()
                            .on_press(move || notice.set(None))
                            .child(
                                text("知道了")
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(move || pal().accent_text),
                            ),
                    )
            },
        ))
        // === ERGONOMIC BOTTOM MULTI-AI COMPOSER DOCK (群问-inspired) ===
        .child(
            view()
                .flex_col()
                
                .px(px(8.0))
                .pt(px(6.0))
                .pb(px(6.0))
                .border_t_1()
                .border_color(move || pal().border)
                .bg(move || pal().surface)
                .child(
                    view()
                        .flex_row()
                        .items_end()
                        .gap(px(8.0))
                        .child(
                            view()
                                .flex_1()
                                .rounded(px(19.0))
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
                                .py(px(5.0))
                                .child(
                                    input()
                                        .test_id("question-input")
                                        .flex_1()
                                        .min_h(px(24.0))
                                        .max_h(px(100.0))
                                        .multiline(true)
                                        .submit_behavior(SubmitBehavior::Submit)
                                        .value(input_text)
                                        .placeholder("输入问题，同时发送到所有已选 AI…")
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
                                .test_id("mobile-send-btn")
                                .h(px(38.0))
                                .px(px(16.0))
                                .rounded(px(19.0))
                                .items_center()
                                .justify_center()
                                .bg(move || {
                                    if answering.get() {
                                        pal().danger
                                    } else {
                                        pal().accent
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
                                        if answering.get() { "停止" } else { "发送" }
                                    })
                                    .text_size(px(13.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(white()),
                                ),
                        ),
                )
        )
        // Bottom safe-area + software keyboard spacer
        .child(
            view()
                .h(move || {
                    let kb = keyboard_height();
                    if kb > px(0.0) {
                        kb
                    } else {
                        safe_area().bottom
                    }
                })
                .bg(move || pal().surface),
        )
}

fn mobile_empty_state(
    selected_channels: Signal<Vec<Channel>>,
    columns: Signal<HashMap<Channel, ChannelColumn>>,
    input_text: Signal<String>,
    show_channel_picker: Signal<bool>,
) -> impl IntoElement {
    let quick_prompts = [
        "Rust quickselect 的时间复杂度和实现",
        "比较 SQLite 和 DuckDB 的适用场景",
        "用通俗的语言解释 HTTPS 握手过程",
    ];

    scroll().flex_1().min_h(px(0.0)).child(
        view()
            .flex_col()
            .gap(px(8.0))
            .px(px(8.0))
            .py(px(8.0))
            // Hero welcome card
            .child(
                view()
                    .flex_col()
                    .gap(px(7.0))
                    .p(px(12.0))
                    .rounded(px(10.0))
                    .border_1()
                    .border_color(move || pal().border)
                    .bg(move || pal().surface)
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                view()
                                    .px(px(9.0))
                                    .py(px(3.0))
                                    .rounded(px(999.0))
                                    .bg(move || pal().accent_soft)
                                    .child(
                                        text("一键群发 · 多 AI 对比")
                                            .text_size(px(11.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(move || pal().accent_text),
                                    ),
                            ),
                    )
                    .child(
                        text("一次提问，同时对比多个 AI 回答")
                            .text_size(px(16.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(move || pal().text_primary),
                    )
                    .child(
                        text("在下方输入问题即可同步发送给所有已选渠道；随时点击上方标签切换单个 AI，或点击「对比」一屏浏览全部回答。")
                            .text_size(px(13.0))
                            .text_color(move || pal().text_secondary),
                    )
                    // Active channels summary pills
                    .child(
                        view()
                            .flex_row()
                            .flex_wrap()
                            .gap(px(6.0))
                            .pt(px(4.0))
                            .child(each(
                                move || selected_channels.get(),
                                |ch| ch.id(),
                                move |ch_sig, _| {
                                    let ch = ch_sig.get();
                                    let st = move || {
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
                                        .px(px(9.0))
                                        .py(px(4.0))
                                        .rounded(px(999.0))
                                        .border_1()
                                        .border_color(move || pal().border_subtle)
                                        .bg(move || pal().surface_subtle)
                                        .child(
                                            view()
                                                .w(px(6.0))
                                                .h(px(6.0))
                                                .rounded(px(999.0))
                                                .bg(move || pal().login_dot(st())),
                                        )
                                        .child(
                                            text(ch.label())
                                                .text_size(px(12.0))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(move || pal().text_primary),
                                        )
                                },
                            ))
                            .child(
                                view()
                                    .px(px(9.0))
                                    .py(px(4.0))
                                    .rounded(px(999.0))
                                    .bg(move || pal().accent_soft)
                                    .cursor_pointer()
                                    .on_press(move || show_channel_picker.set(true))
                                    .child(
                                        text("+ 调整渠道")
                                            .text_size(px(12.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(move || pal().accent_text),
                                    ),
                            ),
                    ),
            )
            // Quick-start prompt chips
            .child(
                view()
                    .flex_col()
                    .gap(px(8.0))
                    .child(
                        text("试试这样问")
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(move || pal().text_muted),
                    )
                    .children(quick_prompts.into_iter().map(move |prompt| {
                        view()
                            .px(px(10.0))
                            .py(px(8.0))
                            .rounded(px(8.0))
                            .border_1()
                            .border_color(move || pal().border)
                            .bg(move || pal().surface)
                            .cursor_pointer()
                            .on_press(move || {
                                input_text.set(prompt.to_string());
                            })
                            .child(
                                text(prompt)
                                    .text_size(px(13.0))
                                    .text_color(move || pal().text_primary),
                            )
                    })),
            ),
    )
}

fn mobile_single_channel_view(
    active_tab: Signal<MobileTab>,
    selected_channels: Signal<Vec<Channel>>,
    columns: Signal<HashMap<Channel, ChannelColumn>>,
    copied_channel: Signal<Option<Channel>>,
    input_text: Signal<String>,
) -> impl IntoElement {
    let current_ch = move || match active_tab.get() {
        MobileTab::Channel(ch) => ch,
        MobileTab::Compare => selected_channels
            .get()
            .first()
            .copied()
            .unwrap_or(Channel::Qq),
    };
    let col_state = move || {
        let ch = current_ch();
        columns
            .get()
            .get(&ch)
            .cloned()
            .unwrap_or_else(|| ChannelColumn::new(ch, LoginState::Guest))
    };

    scroll().flex_1().min_h(px(0.0)).child(
        view()
            .flex_col()
            .gap(px(8.0))
            .px(px(8.0))
            .py(px(8.0))
            .child(each(
                move || col_state().turns,
                |t| t.id,
                move |turn_sig, _| {
                    let is_streaming = move || col_state().status == ColumnStatus::Answering;
                    let ch_now = current_ch();
                    let is_copied = move || copied_channel.get() == Some(current_ch());
                    view()
                        .flex_col()
                        .gap(px(6.0))
                        // Right-aligned user question bubble (群问-inspired)
                        .child(
                            view()
                                .flex_row()
                                .justify_end()
                                .child(
                                    view()
                                        .max_w(percentage(0.88))
                                        .px(px(10.0))
                                        .py(px(6.0))
                                        .rounded(px(12.0))
                                        .border_1()
                                        .border_color(move || pal().accent_border)
                                        .bg(move || pal().accent_soft)
                                        .child(
                                            text_view()
                                                .markdown(move || {
                                                    Some(SharedString::from(question_markdown(
                                                        &turn_sig.get().question,
                                                    )))
                                                })
                                                .links(TextViewLinks::Open)
                                                .text_size(px(12.5))
                                                .text_color(move || pal().text_primary),
                                        ),
                                ),
                        )
                        // Full-width elevated AI answer card
                        .child(
                            view()
                                .flex_col()
                                .gap(px(6.0))
                                .rounded(px(8.0))
                                .border_1()
                                .border_color(move || pal().border)
                                .bg(move || pal().surface)
                                .overflow_hidden()
                                // Compact card header
                                .child(
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .justify_between()
                                        .px(px(10.0))
                                        .py(px(6.0))
                                        .border_b_1()
                                        .border_color(move || pal().border_subtle)
                                        .bg(move || pal().surface_subtle)
                                        .child(
                                            view()
                                                .flex_row()
                                                .items_center()
                                                .gap(px(7.0))
                                                .child(
                                                    view()
                                                        .w(px(7.0))
                                                        .h(px(7.0))
                                                        .rounded(px(999.0))
                                                        .bg(move || {
                                                            let c = col_state();
                                                            match c.status {
                                                                ColumnStatus::Answering => {
                                                                    pal().accent
                                                                }
                                                                ColumnStatus::Done => {
                                                                    pal().success_dot
                                                                }
                                                                ColumnStatus::Error => {
                                                                    pal().danger_dot
                                                                }
                                                                ColumnStatus::Stopped => {
                                                                    pal().warning_dot
                                                                }
                                                                ColumnStatus::Idle => {
                                                                    pal().login_dot(c.login_state)
                                                                }
                                                            }
                                                        }),
                                                )
                                                .child(
                                                    text(move || current_ch().label())
                                                        .text_size(px(13.5))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(move || pal().text_primary),
                                                )
                                                .child(
                                                    text(move || col_state().status_badge())
                                                        .text_size(px(11.5))
                                                        .text_color(move || {
                                                            pal().status_text(col_state().status)
                                                        }),
                                                ),
                                        )
                                        .child(
                                            view()
                                                .px(px(7.0))
                                                .py(px(3.0))
                                                .rounded(px(6.0))
                                                .border_1()
                                                .border_color(move || pal().border)
                                                .bg(move || pal().surface)
                                                .cursor_pointer()
                                                .on_press(move || {
                                                    let raw = turn_sig.get().markdown;
                                                    let (body, _) = split_follow_up_prompts(&raw);
                                                    if !body.trim().is_empty() {
                                                        let text_to_copy = body.trim().to_string();
                                                        spawn(async move {
                                                            let _ = set_clipboard_text(text_to_copy).await;
                                                        });
                                                        copied_channel.set(Some(ch_now));
                                                        set_timeout(
                                                            Duration::from_millis(1400),
                                                            move || {
                                                                if copied_channel.get()
                                                                    == Some(ch_now)
                                                                {
                                                                    copied_channel.set(None);
                                                                }
                                                            },
                                                        );
                                                    }
                                                })
                                                .child(
                                                    text(move || {
                                                        if is_copied() { "已复制" } else { "复制" }
                                                    })
                                                    .text_size(px(11.5))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(move || {
                                                        if is_copied() {
                                                            pal().success
                                                        } else {
                                                            pal().text_secondary
                                                        }
                                                    }),
                                                ),
                                        ),
                                )
                                // Markdown answer body
                                .child(
                                    view()
                                        .flex_col()
                                        .gap(px(6.0))
                                        .px(px(10.0))
                                        .py(px(8.0))
                                        .child(when(
                                            move || {
                                                let t = turn_sig.get();
                                                t.markdown.is_empty() && t.error.is_none()
                                            },
                                            move || {
                                                text(move || {
                                                    if is_streaming() {
                                                        "正在思考并生成回答…"
                                                    } else {
                                                        "(无回答内容)"
                                                    }
                                                })
                                                .text_size(px(13.5))
                                                .text_color(move || pal().text_muted)
                                            },
                                        ))
                                        .child(when(
                                            move || !turn_sig.get().markdown.is_empty(),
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
                                                    .text_size(px(13.5))
                                                    .text_color(move || pal().text_primary)
                                            },
                                        ))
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
                                        .child(when(
                                            move || turn_sig.get().sources.is_some(),
                                            move || {
                                                view()
                                                    .flex_col()
                                                    .gap(px(2.0))
                                                    .pt(px(4.0))
                                                    .border_t_1()
                                                    .border_color(move || pal().border_subtle)
                                                    .child(
                                                        text("参考来源")
                                                            .text_size(px(11.5))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(move || pal().text_muted),
                                                    )
                                                    .child(
                                                        text_view()
                                                            .markdown(move || {
                                                                turn_sig
                                                                    .get()
                                                                    .sources
                                                                    .map(SharedString::from)
                                                            })
                                                            .links(TextViewLinks::Open)
                                                            .text_size(px(12.0))
                                                            .text_color(move || pal().text_secondary),
                                                    )
                                            },
                                        ))
                                        // Clickable follow-up suggestion chips
                                        .child(when(
                                            move || {
                                                let t = turn_sig.get();
                                                let (_, prompts) =
                                                    split_follow_up_prompts(&t.markdown);
                                                !merge_related(&t.related, prompts).is_empty()
                                            },
                                            move || {
                                                view()
                                                    .flex_col()
                                                    .gap(px(4.0))
                                                    .pt(px(6.0))
                                                    .border_t_1()
                                                    .border_color(move || pal().border_subtle)
                                                    .child(
                                                        text("相关问题")
                                                            .text_size(px(11.5))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(move || pal().text_muted),
                                                    )
                                                    .child(
                                                        view()
                                                            .flex_row()
                                                            .flex_wrap()
                                                            .gap(px(6.0))
                                                            .child(each(
                                                                move || {
                                                                    let t = turn_sig.get();
                                                                    let (_, prompts) =
                                                                        split_follow_up_prompts(
                                                                            &t.markdown,
                                                                        );
                                                                    merge_related(
                                                                        &t.related, prompts,
                                                                    )
                                                                    .into_iter()
                                                                    .enumerate()
                                                                    .collect::<Vec<_>>()
                                                                },
                                                                |(idx, _)| *idx,
                                                                move |item, _| {
                                                                    view()
                                                                        .px(px(8.0))
                                                                        .py(px(3.0))
                                                                        .rounded(px(999.0))
                                                                        .border_1()
                                                                        .border_color(move || {
                                                                            pal().accent_border
                                                                        })
                                                                        .bg(move || {
                                                                            pal().accent_soft
                                                                        })
                                                                        .cursor_pointer()
                                                                        .on_press(move || {
                                                                            input_text
                                                                                .set(item.get().1);
                                                                        })
                                                                        .child(
                                                                            text(move || {
                                                                                item.get().1
                                                                            })
                                                                            .text_size(px(12.0))
                                                                            .text_color(move || {
                                                                                pal().accent_text
                                                                            }),
                                                                        )
                                                                },
                                                            )),
                                                    )
                                            },
                                        )),
                                ),
                        )
                },
            )),
    )
}

fn mobile_compare_view(
    selected_channels: Signal<Vec<Channel>>,
    columns: Signal<HashMap<Channel, ChannelColumn>>,
    copied_channel: Signal<Option<Channel>>,
    focused_channel: Signal<Channel>,
    active_tab: Signal<MobileTab>,
) -> impl IntoElement {
    let latest_question = move || {
        let sel = selected_channels.get();
        let map = columns.get();
        for ch in sel {
            if let Some(q) = map.get(&ch).and_then(|c| c.turns.last()).map(|t| t.question.clone()) {
                return q;
            }
        }
        String::new()
    };

    scroll().flex_1().min_h(px(0.0)).child(
        view()
            .flex_col()
            .gap(px(8.0))
            .px(px(8.0))
            .py(px(8.0))
            // Latest question header banner
            .child(
                view()
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(move || pal().accent_border)
                    .bg(move || pal().accent_soft)
                    .child(
                        text(move || format!("对比问题：{}", latest_question()))
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(move || pal().text_primary),
                    ),
            )
            // Vertically stacked channel cards for side-by-side mobile comparison
            .child(each(
                move || selected_channels.get(),
                |ch| ch.id(),
                move |ch_sig, _| {
                    let ch = ch_sig.get();
                    let col_st = move || {
                        columns
                            .get()
                            .get(&ch)
                            .cloned()
                            .unwrap_or_else(|| ChannelColumn::new(ch, LoginState::Guest))
                    };
                    let is_copied = move || copied_channel.get() == Some(ch);
                    view()
                        .flex_col()
                        .rounded(px(8.0))
                        .border_1()
                        .border_color(move || pal().border)
                        .bg(move || pal().surface)
                        .overflow_hidden()
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .px(px(10.0))
                                .py(px(6.0))
                                .border_b_1()
                                .border_color(move || pal().border_subtle)
                                .bg(move || pal().surface_subtle)
                                .child(
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .gap(px(6.0))
                                        .child(
                                            view()
                                                .w(px(7.0))
                                                .h(px(7.0))
                                                .rounded(px(999.0))
                                                .bg(move || {
                                                    let c = col_st();
                                                    match c.status {
                                                        ColumnStatus::Answering => pal().accent,
                                                        ColumnStatus::Done => pal().success_dot,
                                                        ColumnStatus::Error => pal().danger_dot,
                                                        ColumnStatus::Stopped => pal().warning_dot,
                                                        ColumnStatus::Idle => {
                                                            pal().login_dot(c.login_state)
                                                        }
                                                    }
                                                }),
                                        )
                                        .child(
                                            text(ch.label())
                                                .text_size(px(13.0))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(move || pal().text_primary),
                                        )
                                        .child(
                                            text(move || col_st().status_badge())
                                                .text_size(px(11.0))
                                                .text_color(move || {
                                                    pal().status_text(col_st().status)
                                                }),
                                        ),
                                )
                                .child(
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .gap(px(6.0))
                                        .child(
                                            view()
                                                .px(px(7.0))
                                                .py(px(3.0))
                                                .rounded(px(6.0))
                                                .border_1()
                                                .border_color(move || pal().border)
                                                .bg(move || pal().surface)
                                                .cursor_pointer()
                                                .on_press(move || {
                                                    if let Some(raw) =
                                                        col_st().latest_markdown().map(str::to_owned)
                                                    {
                                                        let (body, _) =
                                                            split_follow_up_prompts(&raw);
                                                        if !body.trim().is_empty() {
                                                            let text_to_copy = body.trim().to_string();
                                                        spawn(async move {
                                                            let _ = set_clipboard_text(text_to_copy).await;
                                                        });
                                                            copied_channel.set(Some(ch));
                                                            set_timeout(
                                                                Duration::from_millis(1400),
                                                                move || {
                                                                    if copied_channel.get()
                                                                        == Some(ch)
                                                                    {
                                                                        copied_channel.set(None);
                                                                    }
                                                                },
                                                            );
                                                        }
                                                    }
                                                })
                                                .child(
                                                    text(move || {
                                                        if is_copied() { "已复制" } else { "复制" }
                                                    })
                                                    .text_size(px(11.0))
                                                    .text_color(move || {
                                                        if is_copied() {
                                                            pal().success
                                                        } else {
                                                            pal().text_secondary
                                                        }
                                                    }),
                                                ),
                                        )
                                        .child(
                                            view()
                                                .px(px(7.0))
                                                .py(px(3.0))
                                                .rounded(px(6.0))
                                                .bg(move || pal().accent_soft)
                                                .cursor_pointer()
                                                .on_press(move || {
                                                    focused_channel.set(ch);
                                                    active_tab.set(MobileTab::Channel(ch));
                                                })
                                                .child(
                                                    text("查看 →")
                                                        .text_size(px(11.0))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(move || pal().accent_text),
                                                ),
                                        ),
                                ),
                        )
                        .child(
                            view()
                                .px(px(10.0))
                                .py(px(8.0))
                                .child(when(
                                    move || {
                                        col_st()
                                            .turns
                                            .last()
                                            .map(|t| t.markdown.is_empty() && t.error.is_none())
                                            .unwrap_or(true)
                                    },
                                    move || {
                                        text(move || match col_st().status {
                                            ColumnStatus::Answering => "正在生成回答…",
                                            _ => "暂无内容",
                                        })
                                        .text_size(px(13.0))
                                        .text_color(move || pal().text_muted)
                                    },
                                ))
                                .child(when(
                                    move || {
                                        col_st()
                                            .turns
                                            .last()
                                            .map(|t| !t.markdown.is_empty())
                                            .unwrap_or(false)
                                    },
                                    move || {
                                        text_view()
                                            .markdown(move || {
                                                let md = col_st()
                                                    .turns
                                                    .last()
                                                    .map(|t| t.markdown.clone())
                                                    .unwrap_or_default();
                                                let (body, _) = split_follow_up_prompts(&md);
                                                Some(SharedString::from(body))
                                            })
                                            .options(move || MarkdownOptions {
                                                streaming: col_st().status == ColumnStatus::Answering,
                                                ..Default::default()
                                            })
                                            .selectable(true)
                                            .links(TextViewLinks::Open)
                                            .text_size(px(13.5))
                                            .text_color(move || pal().text_primary)
                                    },
                                ))
                                .child(when(
                                    move || {
                                        col_st()
                                            .turns
                                            .last()
                                            .and_then(|t| t.error.as_ref())
                                            .is_some()
                                    },
                                    move || {
                                        text(move || {
                                            col_st()
                                                .turns
                                                .last()
                                                .and_then(|t| t.error.clone())
                                                .unwrap_or_default()
                                        })
                                        .text_size(px(12.0))
                                        .text_color(move || pal().danger)
                                    },
                                )),
                        )
                },
            )),
    )
}

fn settings_section_title(label: impl Fn() -> String + 'static) -> impl IntoElement {
    text(label)
        .text_size(px(11.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(move || pal().text_muted)
}
