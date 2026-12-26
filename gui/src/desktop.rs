//! Desktop and Web layout for pask-gui.
//!
//! A workspace layout: a left sidebar (brand, New Chat, saved conversations,
//! channel selection with login dots, Logins and Theme), a quiet top bar over
//! the main canvas, a centered welcome state before the first question,
//! side-by-side answer cards, and a rounded composer anchored at the bottom
//! with the channel toggles right above it when the sidebar is hidden.

use std::collections::HashMap;
use std::rc::Rc;

use nsh_base::text_view::{CodeBlock, MarkdownOptions, TextViewLinks, text_view};
use nsh_base::{HandleEdge, ResizeHandleState, input, resize_handle};
use nsh_core::element::ImageSrc;
use nsh_core::prelude::*;
use pask_cli::{Channel, Image, LoginState};

use crate::attach;
use crate::backend::{BackendCmd, BackendHandle};
use crate::palette::Palette;
use crate::state::{
    ChannelColumn, ColumnStatus, ThemeMode, login_state_label, merge_related, question_markdown,
    split_follow_up_prompts, toggle_channel,
};

fn pal() -> Palette {
    Palette::for_dark(dark())
}

/// Sidebar width in points.
pub(crate) const SIDEBAR_W: f32 = 248.0;
const SIDEBAR_MIN_W: f32 = 184.0;
const SIDEBAR_MAX_W: f32 = 480.0;
const WORKSPACE_MIN_W: f32 = 440.0;
/// Below this window width the sidebar hides itself so the answer cards keep room.
const SIDEBAR_MIN_WINDOW_W: f32 = 1080.0;
const COLUMN_MIN_W: f32 = 240.0;
const COLUMN_MAX_W: f32 = 960.0;
const COLUMN_GAP: f32 = 12.0;
const COLUMN_SIDE_PADDING: f32 = 16.0;
// Put each column handle in its trailing gap, outside the selectable answer.
const COLUMN_HANDLE_INSET: f32 = -7.0;

const PANEL_ICON: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round"><rect x="3" y="4" width="18" height="16" rx="3"/><path d="M9 4v16"/></svg>"#;
const SEND_ICON: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M12 19V5m-6 6 6-6 6 6"/></svg>"#;
const STOP_ICON: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="6" y="6" width="12" height="12" rx="2" fill="currentColor"/></svg>"#;

const PASK_LOGO_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="128" height="128" viewBox="0 0 1024 1024"><defs><linearGradient id="bg" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#3b5bff"/><stop offset="0.55" stop-color="#5b4bf5"/><stop offset="1" stop-color="#8b3df0"/></linearGradient></defs><rect width="1024" height="1024" rx="228" fill="url(#bg)"/><rect x="236" y="214" width="118" height="600" rx="59" fill="#ffffff"/><path d="M354 214h150c150 0 246 84 246 196s-96 196-246 196H354z" fill="#ffffff"/><path d="M372 318h126c78 0 130 36 130 92s-52 92-130 92H372z" fill="#4f4cf2"/><rect x="640" y="640" width="176" height="46" rx="23" fill="#ffffff" opacity="0.95"/><rect x="640" y="716" width="132" height="46" rx="23" fill="#ffffff" opacity="0.78"/><rect x="640" y="792" width="88" height="46" rx="23" fill="#ffffff" opacity="0.6"/></svg>"##;

fn pask_logo(size: f32) -> impl IntoElement {
    svg(ImageSrc::svg_markup(PASK_LOGO_SVG))
        .w(px(size))
        .h(px(size))
        .flex_shrink_0()
}

/// Brand color of each AI channel, used for its monogram badge.
fn channel_color(ch: Channel) -> Rgba {
    match ch {
        Channel::Qq => rgb(0x0f9d8a),
        Channel::Metaso => rgb(0x2563eb),
        Channel::Glm => rgb(0x3b5bdb),
        Channel::Kimi => rgb(0x111827),
        Channel::Kagi => rgb(0xf59e0b),
        Channel::Gpt => rgb(0x10a37f),
        Channel::Gemini => rgb(0x7c5cff),
        Channel::Doubao => rgb(0x4f6ef7),
    }
}

fn channel_monogram(ch: Channel) -> &'static str {
    match ch {
        Channel::Qq => "元",
        Channel::Metaso => "秘",
        Channel::Glm => "智",
        Channel::Kimi => "K",
        Channel::Kagi => "Ka",
        Channel::Gpt => "G",
        Channel::Gemini => "Ge",
        Channel::Doubao => "豆",
    }
}

fn channel_badge(ch: Channel, size: f32) -> impl IntoElement {
    view()
        .w(px(size))
        .h(px(size))
        .flex_shrink_0()
        .rounded(px(size * 0.3))
        .items_center()
        .justify_center()
        .bg(channel_color(ch))
        .child(
            text(channel_monogram(ch))
                .text_size(px(size * 0.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(white()),
        )
}

const STARTERS: [&str; 4] = [
    "用 Rust 写一个 quickselect 算法",
    "解释一下 TCP 三次握手",
    "对比几种常见排序算法的时间复杂度",
    "帮我写一封简洁的项目进度邮件",
];

#[derive(Clone)]
pub struct DesktopAppProps {
    pub selected_channels: Signal<Vec<Channel>>,
    pub focused_channel: Signal<Channel>,
    pub solo_mode: Signal<bool>,
    pub theme_mode: Signal<ThemeMode>,
    pub show_login_panel: Signal<bool>,
    pub show_history_panel: Signal<bool>,
    pub sidebar_preference: Signal<Option<bool>>,
    pub sidebar_width: Signal<f32>,
    pub channel_widths: Signal<HashMap<Channel, f32>>,
    pub input_text: Signal<String>,
    pub attachments: Signal<Vec<Image>>,
    pub(crate) conversations: Signal<Vec<crate::conversations::Conversation>>,
    pub(crate) active_chat: Signal<Option<usize>>,
    pub(crate) open_chat: Rc<dyn Fn(usize)>,
    pub answering: Signal<bool>,
    pub notice: Signal<Option<String>>,
    pub copied_turn: Signal<Option<(Channel, usize)>>,
    pub logging_in_channel: Signal<Option<Channel>>,
    pub columns: Signal<HashMap<Channel, ChannelColumn>>,
    pub backend_stored: Stored<BackendHandle>,
    pub submit_question: Rc<dyn Fn(String)>,
    pub do_reset: Rc<dyn Fn()>,
}

fn col_of(columns: Signal<HashMap<Channel, ChannelColumn>>, ch: Channel) -> ChannelColumn {
    columns
        .get()
        .get(&ch)
        .cloned()
        .unwrap_or_else(|| ChannelColumn::new(ch, LoginState::Guest))
}

/// Quiet ghost button used in the top bar and panels.
fn ghost_btn(
    label: impl Fn() -> String + 'static,
    active: impl Fn() -> bool + Copy + 'static,
    on_click: impl Fn() + 'static,
) -> impl IntoElement {
    view()
        .px(px(10.0))
        .py(px(5.0))
        .rounded(px(8.0))
        .bg(move || {
            if active() {
                pal().accent_soft
            } else {
                pal().surface
            }
        })
        .hover(move |s| {
            s.bg(if active() {
                pal().accent_soft
            } else {
                pal().surface_subtle
            })
        })
        .cursor_pointer()
        .on_press(on_click)
        .child(
            text(label)
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .whitespace_nowrap()
                .text_color(move || {
                    if active() {
                        pal().accent_text
                    } else {
                        pal().text_secondary
                    }
                }),
        )
}

/// Small square icon button (sidebar toggle).
fn sidebar_toggle(label: &'static str, on_click: impl Fn() + 'static) -> impl IntoElement {
    view()
        .test_id("sidebar-toggle")
        .role(AccessibilityRole::Button)
        .label(label)
        .w(px(30.0))
        .h(px(30.0))
        .flex_shrink_0()
        .rounded(px(8.0))
        .items_center()
        .justify_center()
        .hover(|s| s.bg(pal().surface_subtle))
        .cursor_pointer()
        .on_press(on_click)
        .child(
            svg(ImageSrc::svg_markup(PANEL_ICON))
                .w(px(18.0))
                .h(px(18.0))
                .text_color(move || pal().text_secondary),
        )
}

/// A channel toggle pill: login dot + label. Selected pills use the accent
/// text color, which the headless tests read to know the selection.
fn channel_pill(
    ch: Channel,
    selected_channels: Signal<Vec<Channel>>,
    focused_channel: Signal<Channel>,
    columns: Signal<HashMap<Channel, ChannelColumn>>,
) -> impl IntoElement {
    let is_selected = move || selected_channels.get().contains(&ch);
    let login_st = move || col_of(columns, ch).login_state;
    view()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .px(px(10.0))
        .py(px(4.5))
        .rounded(px(999.0))
        .border_1()
        .border_color(move || {
            if is_selected() {
                pal().accent_border
            } else {
                pal().border
            }
        })
        .bg(move || {
            if is_selected() {
                pal().accent_soft
            } else {
                pal().surface
            }
        })
        .hover(move |s| {
            s.bg(if is_selected() {
                pal().accent_soft
            } else {
                pal().surface_subtle
            })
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
                .w(px(6.5))
                .h(px(6.5))
                .flex_shrink_0()
                .rounded(px(999.0))
                .bg(move || pal().login_dot(login_st())),
        )
        .child(
            text(ch.label())
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .whitespace_nowrap()
                .text_color(move || {
                    if is_selected() {
                        pal().accent_text
                    } else {
                        pal().text_secondary
                    }
                }),
        )
}

fn section_label(label: impl Fn() -> String + 'static) -> impl IntoElement {
    text(label)
        .text_size(px(11.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(move || pal().text_muted)
}

fn wrapping_code_block(code: CodeBlock) -> impl IntoElement {
    view()
        .w_full()
        .min_w(px(0.0))
        .flex_col()
        .gap(px(4.0))
        .rounded(px(10.0))
        .border_1()
        .border_color(move || pal().border_subtle)
        .bg(move || pal().surface_subtle)
        .px(px(12.0))
        .py(px(10.0))
        .child(when(
            {
                let has_lang = code.language.is_some();
                move || has_lang
            },
            {
                let lang = code.language.clone().unwrap_or_default();
                move || {
                    text(lang.clone())
                        .text_size(px(10.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || pal().text_muted)
                }
            },
        ))
        .child(
            text(code.code.clone())
                .w_full()
                .min_w(px(0.0))
                .whitespace_normal()
                .font_family("Noto Sans Mono")
                .text_size(px(12.5))
                .line_height(px(18.5))
                .text_color(move || pal().text_primary),
        )
}

fn sidebar_max_width(viewport: f32) -> f32 {
    if viewport <= 0.0 {
        SIDEBAR_MAX_W
    } else {
        (viewport - WORKSPACE_MIN_W).clamp(SIDEBAR_MIN_W, SIDEBAR_MAX_W)
    }
}

/// A preferred width is fixed; columns not yet dragged share the remaining room.
/// A multi-column row may overflow, but a lone column always fills the workspace.
fn answer_widths(
    channels: &[Channel],
    preferred: &HashMap<Channel, f32>,
    workspace: f32,
) -> HashMap<Channel, f32> {
    let available = workspace
        - 2.0 * COLUMN_SIDE_PADDING
        - channels.len().saturating_sub(1) as f32 * COLUMN_GAP;
    if let [ch] = channels {
        return HashMap::from([(*ch, available.max(COLUMN_MIN_W))]);
    }
    let fixed: f32 = channels.iter().filter_map(|ch| preferred.get(ch)).sum();
    let flexible = channels
        .iter()
        .filter(|ch| !preferred.contains_key(ch))
        .count();
    let share = ((available - fixed) / flexible.max(1) as f32).max(COLUMN_MIN_W);
    channels
        .iter()
        .map(|ch| (*ch, preferred.get(ch).copied().unwrap_or(share)))
        .collect()
}

fn width_handle(
    label: impl Into<SharedString>,
    inset: f32,
    width: impl Fn() -> f32 + 'static,
    set_width: impl Fn(f32) + Copy + 'static,
) -> impl IntoElement {
    let start = stored(0.0);
    let state = signal(ResizeHandleState::Idle);
    let resize = move |offset: &Points| set_width(start.get() + offset.0);
    view()
        .absolute()
        .top(px(0.0))
        .bottom(px(0.0))
        .right(px(inset))
        .w(px(5.0))
        .child(
            resize_handle()
                .edge(HandleEdge::Trailing)
                .accessibility_label(Some(label.into()))
                .on_state_change(move |s: &ResizeHandleState| state.set(*s))
                .on_drag_start(move || {
                    start.replace(untracked(&width));
                })
                .on_drag_move(resize)
                .on_drag_end(move |offset: &Points| {
                    if offset.0 != 0.0 {
                        resize(offset);
                    }
                })
                .child(
                    view()
                        .absolute()
                        .right(px(1.0))
                        .top(relative(0.5))
                        .translate_y(relative(-0.5))
                        .w(px(2.0))
                        .h(px(28.0))
                        .rounded(px(1.0))
                        .pointer_events(PointerEvents::None)
                        .bg(move || {
                            if state.get() == ResizeHandleState::Idle {
                                pal().border_strong
                            } else {
                                pal().accent
                            }
                        }),
                ),
        )
}

pub fn render_desktop_app(p: DesktopAppProps) -> impl IntoElement {
    let DesktopAppProps {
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
        open_chat,
        answering,
        notice,
        copied_turn,
        logging_in_channel,
        columns,
        backend_stored,
        submit_question,
        do_reset,
    } = p;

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

    let sidebar_visible = move || {
        sidebar_preference.get().unwrap_or_else(|| {
            let w = window().width.0;
            w <= 0.0 || w >= SIDEBAR_MIN_WINDOW_W
        })
    };
    let sidebar_size = move || sidebar_width.get().min(sidebar_max_width(window().width.0));
    let workspace_width = move || {
        window().width.0
            - if sidebar_visible() {
                sidebar_size()
            } else {
                0.0
            }
    };
    let widths = computed(move || {
        let workspace = workspace_width();
        visible_channels.with(|channels| {
            channel_widths.with(|preferred| answer_widths(channels, preferred, workspace))
        })
    });

    let input_ref = element_ref();
    let reset_chat = move || {
        do_reset();
        input_ref.focus();
    };

    let has_turns = move || {
        visible_channels
            .get()
            .iter()
            .any(|&ch| !col_of(columns, ch).turns.is_empty())
    };

    // ---------- Sidebar ----------
    let reset_sidebar = reset_chat.clone();
    let open_chat = stored(open_chat);
    let history = computed(move || {
        conversations.with(|list| {
            list.iter()
                .map(|chat| (chat.id, chat.label()))
                .collect::<Vec<_>>()
        })
    });
    let sidebar = move || {
        let reset_sidebar = reset_sidebar.clone();
        view()
            .test_id("desktop-sidebar")
            .w(move || px(sidebar_size()))
            .flex_shrink_0()
            .h_full()
            .flex_col()
            .border_r_1()
            .border_color(move || pal().border)
            .bg(move || pal().surface_subtle)
            // Brand row
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px(px(16.0))
                    .pt(px(16.0))
                    .pb(px(12.0))
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap(px(9.0))
                            .child(pask_logo(26.0))
                            .child(
                                text("pask")
                                    .text_size(px(16.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(move || pal().text_primary),
                            ),
                    )
                    .child(sidebar_toggle("收起侧栏", move || {
                        sidebar_preference.set(Some(false))
                    })),
            )
            // New Chat primary action
            .child(
                view().px(px(12.0)).pb(px(8.0)).child(
                    view()
                        .test_id("desktop-new-chat")
                        .role(AccessibilityRole::Button)
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .px(px(12.0))
                        .py(px(8.0))
                        .rounded(px(10.0))
                        .border_1()
                        .border_color(move || pal().border_strong)
                        .bg(move || pal().surface)
                        .shadow_sm()
                        .hover(|s| s.bg(pal().surface_recessed))
                        .cursor_pointer()
                        .on_press(reset_sidebar)
                        .child(
                            text("+")
                                .text_size(px(15.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || pal().accent),
                        )
                        .child(
                            text("New Chat")
                                .text_size(px(13.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(move || pal().text_primary),
                        ),
                ),
            )
            // Channels
            .child(
                view()
                    .flex_col()
                    .gap(px(8.0))
                    .px(px(16.0))
                    .pt(px(10.0))
                    .pb(px(6.0))
                    .child(section_label(move || {
                        format!("渠道 · {} 已选", selected_channels.get().len())
                    }))
                    .child(view().flex_row().flex_wrap().gap(px(6.0)).children(
                        Channel::ALL.iter().copied().map(move |ch| {
                            channel_pill(ch, selected_channels, focused_channel, columns)
                        }),
                    )),
            )
            // History
            .child(
                view()
                    .flex_1()
                    .min_h(px(0.0))
                    .flex_col()
                    .gap(px(6.0))
                    .px(px(12.0))
                    .pt(px(14.0))
                    .child(view().px(px(4.0)).child(section_label(move || {
                        format!("History ({})", history.get().len())
                    })))
                    .child(when(
                        move || history.get().is_empty(),
                        move || {
                            view().px(px(4.0)).child(
                                text("提问后会出现在这里")
                                    .text_size(px(12.0))
                                    .text_color(move || pal().text_muted),
                            )
                        },
                    ))
                    .child(scroll().flex_1().min_h(px(0.0)).child(
                        view().flex_col().gap(px(2.0)).child(each(
                            move || history.get(),
                            |(id, _)| *id,
                            move |entry, _| {
                                let question = move || entry.get().1;
                                view()
                                    .test_id("desktop-history-item")
                                    .role(AccessibilityRole::Button)
                                    .label(question)
                                    .px(px(8.0))
                                    .py(px(6.0))
                                    .rounded(px(8.0))
                                    .bg(move || {
                                        if active_chat.get() == Some(entry.get().0) {
                                            pal().surface_recessed
                                        } else {
                                            pal().surface_subtle
                                        }
                                    })
                                    .hover(|s| s.bg(pal().surface_recessed))
                                    .cursor_pointer()
                                    .on_press(move || {
                                        open_chat.with(|open| open(entry.get().0));
                                        input_ref.focus();
                                    })
                                    .child(
                                        text(question)
                                            .truncate()
                                            .text_size(px(12.5))
                                            .text_color(move || pal().text_secondary),
                                    )
                            },
                        )),
                    )),
            )
            // Footer: Logins + Theme
            .child(
                view()
                    .flex_col()
                    .gap(px(2.0))
                    .px(px(8.0))
                    .py(px(8.0))
                    .border_t_1()
                    .border_color(move || pal().border)
                    .child(sidebar_nav_item(
                        "Logins",
                        move || {
                            let cols = columns.get();
                            let need = Channel::ALL
                                .iter()
                                .filter(|ch| ch.supports_login())
                                .filter(|ch| {
                                    cols.get(*ch)
                                        .map(|c| c.login_state == LoginState::NeedsLogin)
                                        .unwrap_or(false)
                                })
                                .count();
                            if need > 0 {
                                format!("{need} 个待登录")
                            } else {
                                String::new()
                            }
                        },
                        move || show_login_panel.get(),
                        move || {
                            show_history_panel.set(false);
                            show_login_panel.update(|v| *v = !*v);
                            backend_stored.with(|b| b.send(BackendCmd::RefreshLogin));
                        },
                    ))
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .px(px(8.0))
                            .py(px(7.0))
                            .rounded(px(8.0))
                            .hover(|s| s.bg(pal().surface_recessed))
                            .cursor_pointer()
                            .on_press(move || {
                                let next = theme_mode.get().next();
                                theme_mode.set(next);
                                set_color_scheme(match next {
                                    ThemeMode::System => Appearance::System,
                                    ThemeMode::Light => Appearance::Light,
                                    ThemeMode::Dark => Appearance::Dark,
                                });
                            })
                            .child(
                                text(move || theme_mode.get().label().to_string())
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(move || pal().text_secondary),
                            ),
                    ),
            )
            .child(width_handle(
                "调整侧栏宽度",
                0.0,
                sidebar_size,
                move |width| {
                    sidebar_width
                        .set(width.clamp(SIDEBAR_MIN_W, sidebar_max_width(window().width.0)));
                },
            ))
    };

    // ---------- Top bar ----------
    let reset_top = reset_chat;
    let top_bar = move || {
        let reset_top = reset_top.clone();
        let hidden = move || !sidebar_visible();
        view()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .px(px(16.0))
            .min_h(px(52.0))
            .py(px(10.0))
            .flex_shrink_0()
            .border_b_1()
            .border_color(move || pal().border_subtle)
            .bg(move || pal().canvas)
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .gap(px(10.0))
                    .flex_1()
                    .min_w(px(0.0))
                    .child(when(hidden, move || {
                        sidebar_toggle("展开侧栏", move || {
                            show_history_panel.set(false);
                            sidebar_preference.set(Some(true));
                        })
                    }))
                    .child(when(hidden, move || pask_logo(22.0)))
                    .child(when(hidden, move || {
                        text("pask")
                            .text_size(px(15.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(move || pal().text_primary)
                    }))
                    .child(
                        text(move || {
                            let vis = visible_channels.get();
                            if !has_turns() {
                                "新对话".to_string()
                            } else if solo_mode.get() {
                                format!("Solo · {}", vis.first().map(|c| c.label()).unwrap_or("-"))
                            } else {
                                format!("多渠道对比 · {} 个渠道", vis.len())
                            }
                        })
                        .text_size(px(13.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .whitespace_nowrap()
                        .text_color(move || pal().text_primary),
                    ),
            )
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .gap(px(4.0))
                    .child(when(hidden, {
                        let reset_top = reset_top.clone();
                        move || {
                            let reset_top = reset_top.clone();
                            ghost_btn(move || "New Chat".to_string(), move || false, reset_top)
                        }
                    }))
                    .child(ghost_btn(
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
                    .child(when(hidden, move || {
                        ghost_btn(
                            move || format!("History ({})", history.get().len()),
                            move || show_history_panel.get(),
                            move || {
                                show_login_panel.set(false);
                                show_history_panel.update(|v| *v = !*v);
                            },
                        )
                    }))
                    .child(when(hidden, move || {
                        ghost_btn(
                            move || "Logins".to_string(),
                            move || show_login_panel.get(),
                            move || {
                                show_history_panel.set(false);
                                show_login_panel.update(|v| *v = !*v);
                                backend_stored.with(|b| b.send(BackendCmd::RefreshLogin));
                            },
                        )
                    }))
                    .child(when(hidden, move || {
                        ghost_btn(
                            move || theme_mode.get().label().to_string(),
                            move || false,
                            move || {
                                let next = theme_mode.get().next();
                                theme_mode.set(next);
                                set_color_scheme(match next {
                                    ThemeMode::System => Appearance::System,
                                    ThemeMode::Light => Appearance::Light,
                                    ThemeMode::Dark => Appearance::Dark,
                                });
                            },
                        )
                    })),
            )
    };

    // ---------- Login manager panel ----------
    let login_panel = move || {
        when(
            move || show_login_panel.get(),
            move || {
                view()
                    .flex_col()
                    .gap(px(10.0))
                    .mx(px(16.0))
                    .mt(px(12.0))
                    .px(px(16.0))
                    .py(px(12.0))
                    .rounded(px(12.0))
                    .border_1()
                    .border_color(move || pal().border)
                    .bg(move || pal().surface)
                    .shadow_sm()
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
                            .child(ghost_btn(
                                move || "Close".to_string(),
                                move || false,
                                move || show_login_panel.set(false),
                            )),
                    )
                    .child(
                        view().flex_row().flex_wrap().gap(px(8.0)).children(
                            Channel::ALL
                                .iter()
                                .copied()
                                .filter(|ch| ch.supports_login())
                                .map(move |ch| {
                                    let st = move || col_of(columns, ch).login_state;
                                    let busy = move || logging_in_channel.get() == Some(ch);
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .gap(px(8.0))
                                        .px(px(10.0))
                                        .py(px(6.0))
                                        .rounded(px(10.0))
                                        .border_1()
                                        .border_color(move || pal().border)
                                        .bg(move || pal().surface_subtle)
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
                                                .rounded(px(7.0))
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
                                                    .rounded(px(7.0))
                                                    .border_1()
                                                    .border_color(move || pal().border)
                                                    .bg(move || pal().surface)
                                                    .hover(|s| s.opacity(0.85))
                                                    .cursor_pointer()
                                                    .on_press(move || {
                                                        if answering.get() {
                                                            notice.set(Some(
                                                                "请先停止当前回答，再退出登录。"
                                                                    .into(),
                                                            ));
                                                        } else {
                                                            backend_stored.with(|b| {
                                                                b.send(BackendCmd::Logout(ch))
                                                            });
                                                        }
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
        )
    };

    // ---------- History panel ----------
    let history_panel = move || {
        when(
            move || !sidebar_visible() && show_history_panel.get(),
            move || {
                view()
                    .flex_col()
                    .gap(px(10.0))
                    .mx(px(16.0))
                    .mt(px(12.0))
                    .px(px(16.0))
                    .py(px(12.0))
                    .rounded(px(12.0))
                    .border_1()
                    .border_color(move || pal().border)
                    .bg(move || pal().surface)
                    .shadow_sm()
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .child(
                                text("Conversations")
                                    .text_size(px(13.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(move || pal().text_primary),
                            )
                            .child(ghost_btn(
                                move || "Close".to_string(),
                                move || false,
                                move || show_history_panel.set(false),
                            )),
                    )
                    .child(when(
                        move || history.get().is_empty(),
                        move || {
                            text("No conversations yet.")
                                .text_size(px(12.5))
                                .text_color(move || pal().text_muted)
                        },
                    ))
                    .child(view().flex_row().flex_wrap().gap(px(8.0)).child(each(
                        move || history.get(),
                        |(id, _)| *id,
                        move |entry, _| {
                            view()
                                .test_id("desktop-history-item")
                                .px(px(11.0))
                                .py(px(6.0))
                                .rounded(px(8.0))
                                .border_1()
                                .border_color(move || pal().border)
                                .bg(move || pal().surface_subtle)
                                .hover(|s| s.opacity(0.85))
                                .cursor_pointer()
                                .on_press(move || {
                                    open_chat.with(|open| open(entry.get().0));
                                    input_ref.focus();
                                })
                                .child(
                                    text(move || entry.get().1)
                                        .text_size(px(12.5))
                                        .text_color(move || pal().text_primary),
                                )
                        },
                    )))
            },
        )
    };

    // ---------- Welcome / empty state ----------
    let submit_starter = submit_question.clone();
    let welcome = move || {
        let submit_starter = submit_starter.clone();
        view()
            .test_id("desktop-welcome")
            .flex_1()
            .min_h(px(0.0))
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(12.0))
            .px(px(24.0))
            .py(px(24.0))
            .child(pask_logo(60.0))
            .child(
                text("一次提问，多个 AI 一起回答")
                    .text_size(px(24.0))
                    .font_weight(FontWeight::BOLD)
                    .text_color(move || pal().text_primary),
            )
            .child(
                text("同时向多个渠道提问，并排对比它们的回答")
                    .text_size(px(14.0))
                    .text_color(move || pal().text_secondary),
            )
            // Active channels and their readiness
            .child(
                view()
                    .flex_row()
                    .flex_wrap()
                    .justify_center()
                    .gap(px(8.0))
                    .pt(px(8.0))
                    .child(each(
                        visible_channels,
                        |ch| *ch,
                        move |ch_sig, _| {
                            let ch = ch_sig.get();
                            view()
                                .flex_row()
                                .items_center()
                                .gap(px(7.0))
                                .pl(px(5.0))
                                .pr(px(11.0))
                                .py(px(4.0))
                                .rounded(px(999.0))
                                .border_1()
                                .border_color(move || pal().border)
                                .bg(move || pal().surface)
                                .child(channel_badge(ch, 20.0))
                                .child(
                                    text(move || format!("{} · Ready", ch.label()))
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(move || pal().text_primary),
                                )
                                .child(
                                    view().w(px(6.5)).h(px(6.5)).rounded(px(999.0)).bg(move || {
                                        pal().login_dot(col_of(columns, ch).login_state)
                                    }),
                                )
                                .child(
                                    text(move || {
                                        login_state_label(col_of(columns, ch).login_state)
                                    })
                                    .text_size(px(11.5))
                                    .text_color(move || pal().text_muted),
                                )
                        },
                    )),
            )
            // Starter suggestions
            .child(
                view()
                    .flex_row()
                    .flex_wrap()
                    .justify_center()
                    .gap(px(10.0))
                    .pt(px(16.0))
                    .max_w(px(760.0))
                    .children(STARTERS.iter().map(move |&s| {
                        let submit_starter = submit_starter.clone();
                        view()
                            .test_id("desktop-starter")
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .px(px(14.0))
                            .py(px(9.0))
                            .rounded(px(12.0))
                            .border_1()
                            .border_color(move || pal().border)
                            .bg(move || pal().surface)
                            .hover(|s| s.bg(pal().surface_subtle).border_color(pal().accent_border))
                            .cursor_pointer()
                            .on_press(move || submit_starter(s.to_string()))
                            .child(
                                text(s)
                                    .text_size(px(13.0))
                                    .text_color(move || pal().text_secondary),
                            )
                            .child(
                                text("↗")
                                    .text_size(px(12.0))
                                    .text_color(move || pal().text_muted),
                            )
                    })),
            )
    };

    // ---------- Answer cards ----------
    let retry_submit = submit_question.clone();
    let cards = move || {
        let retry_submit = retry_submit.clone();
        scroll()
            .test_id("desktop-columns")
            .horizontal()
            .flex_1()
            .min_h(px(0.0))
            .child(
                view()
                    .w(move || {
                        let content_width = widths.with(|widths| {
                            widths.values().sum::<f32>()
                                + widths.len().saturating_sub(1) as f32 * COLUMN_GAP
                                + 2.0 * COLUMN_SIDE_PADDING
                        });
                        px(workspace_width().max(content_width))
                    })
                    .h_full()
                    .flex_row()
                    .gap(px(COLUMN_GAP))
                    .px(px(COLUMN_SIDE_PADDING))
                    .pt(px(14.0))
                    .pb(px(12.0))
                    .child(each(
                        visible_channels,
                        |ch| *ch,
                        move |ch_sig, _| {
                            let ch = ch_sig.get();
                            let width = move || {
                                widths
                                    .with(|widths| widths.get(&ch).copied().unwrap_or(COLUMN_MIN_W))
                            };
                            view()
                                .test_id("desktop-answer-column")
                                .w(move || px(width()))
                                .min_h(px(0.0))
                                .flex_shrink_0()
                                .flex_col()
                                .child(channel_card(
                                    ch,
                                    columns,
                                    focused_channel,
                                    solo_mode,
                                    copied_turn,
                                    input_text,
                                    answering,
                                    backend_stored,
                                    retry_submit.clone(),
                                ))
                                .child(when(
                                    move || visible_channels.with(|chs| chs.len() > 1),
                                    move || {
                                        width_handle(
                                            format!("调整{}列宽", ch.label()),
                                            COLUMN_HANDLE_INSET,
                                            width,
                                            move |size| {
                                                let max = workspace_width().max(COLUMN_MAX_W);
                                                channel_widths.update(|widths| {
                                                    widths
                                                        .insert(ch, size.clamp(COLUMN_MIN_W, max));
                                                });
                                            },
                                        )
                                    },
                                ))
                        },
                    )),
            )
    };

    // ---------- Composer ----------
    let submit_input = submit_question.clone();
    let submit_btn = submit_question.clone();
    let composer = move || {
        let submit_input = submit_input.clone();
        let submit_btn = submit_btn.clone();
        let can_send = move || !input_text.get().trim().is_empty();
        view()
            .flex_shrink_0()
            .flex_col()
            .items_center()
            .gap(px(8.0))
            .px(px(16.0))
            .pt(px(4.0))
            .pb(px(12.0))
            .bg(move || pal().canvas)
            // Channel toggles sit right above the composer while the sidebar is hidden.
            .child(when(
                move || !sidebar_visible(),
                move || {
                    view()
                        .w_full()
                        .max_w(px(920.0))
                        .flex_row()
                        .items_center()
                        .justify_center()
                        .flex_wrap()
                        .gap(px(6.0))
                        .child(
                            text("提问渠道")
                                .text_size(px(11.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(move || pal().text_muted)
                                .pr(px(2.0)),
                        )
                        .children(Channel::ALL.iter().copied().map(move |ch| {
                            channel_pill(ch, selected_channels, focused_channel, columns)
                        }))
                },
            ))
            .child(
                view()
                    .test_id("desktop-composer")
                    .w_full()
                    .max_w(px(920.0))
                    .flex_col()
                    .gap(px(6.0))
                    .px(px(10.0))
                    .pt(px(10.0))
                    .pb(px(8.0))
                    .rounded(px(22.0))
                    .border_1()
                    .border_color(move || pal().border_strong)
                    .bg(move || pal().surface)
                    .shadow_md()
                    .child(attach::preview_strip(attachments))
                    .child(
                        view().px(px(6.0)).child(
                            input()
                                .test_id("question-input")
                                .element_ref(&input_ref)
                                .min_h(px(38.0))
                                .max_h(px(140.0))
                                .multiline(true)
                                .submit_behavior(SubmitBehavior::Submit)
                                .value(input_text)
                                .placeholder("输入问题，同时问多个渠道…")
                                .text_size(px(14.5))
                                .text_color(move || pal().text_primary)
                                .on_change(move |val: &str| input_text.set(val.to_string()))
                                .on_submit(move |val: &str| submit_input(val.to_string())),
                        ),
                    )
                    .child(
                        view()
                            .test_id("desktop-composer-actions")
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .child(when(
                                || attach::ENABLED,
                                move || {
                                    view()
                                        .rounded(px(999.0))
                                        .hover(|s| s.bg(pal().surface_subtle))
                                        .child(attach::image_button(
                                            "image-button",
                                            attachments,
                                            notice,
                                            36.0,
                                        ))
                                },
                            ))
                            .child(
                                text(move || {
                                    if answering.get() {
                                        "正在生成回答… Esc 可停止"
                                    } else {
                                        "Enter 发送 · Shift+Enter 换行 · ↑↓ 历史"
                                    }
                                })
                                .flex_1()
                                .min_w(px(0.0))
                                .truncate()
                                .text_size(px(11.0))
                                .text_color(move || pal().text_muted),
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
                                .text_size(px(11.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(move || pal().text_muted),
                            )
                            .child(
                                view()
                                    .test_id("desktop-send-btn")
                                    .role(AccessibilityRole::Button)
                                    .label(move || if answering.get() { "停止" } else { "发送" })
                                    .disabled(move || !answering.get() && !can_send())
                                    .w(px(36.0))
                                    .h(px(36.0))
                                    .flex_shrink_0()
                                    .rounded(px(999.0))
                                    .items_center()
                                    .justify_center()
                                    .bg(move || {
                                        if answering.get() {
                                            pal().danger
                                        } else if can_send() {
                                            pal().send_bg
                                        } else {
                                            pal().surface_recessed
                                        }
                                    })
                                    .hover(|s| s.opacity(0.88))
                                    .cursor_pointer()
                                    .on_press(move || {
                                        if answering.get() {
                                            backend_stored.with(|b| b.send(BackendCmd::Stop));
                                        } else if can_send() {
                                            submit_btn(input_text.get());
                                        }
                                    })
                                    .child(dynamic(move || {
                                        svg(ImageSrc::svg_markup(if answering.get() {
                                            STOP_ICON
                                        } else {
                                            SEND_ICON
                                        }))
                                        .w(px(20.0))
                                        .h(px(20.0))
                                        .text_color(
                                            move || {
                                                if answering.get() {
                                                    white()
                                                } else if can_send() {
                                                    pal().send_fg.into()
                                                } else {
                                                    pal().text_muted.into()
                                                }
                                            },
                                        )
                                    })),
                            ),
                    ),
            )
    };

    // ---------- Notice ----------
    let notice_bar = move || {
        when(
            move || notice.get().is_some(),
            move || {
                view().flex_row().justify_center().px(px(16.0)).child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(12.0))
                        .px(px(12.0))
                        .py(px(6.0))
                        .rounded(px(10.0))
                        .border_1()
                        .border_color(move || pal().border)
                        .bg(move || pal().surface)
                        .child(
                            text(move || notice.get().unwrap_or_default())
                                .text_size(px(12.0))
                                .text_color(move || pal().text_secondary),
                        )
                        .child(
                            view()
                                .px(px(6.0))
                                .py(px(2.0))
                                .rounded(px(6.0))
                                .hover(|s| s.bg(pal().surface_subtle))
                                .cursor_pointer()
                                .on_press(move || notice.set(None))
                                .child(
                                    text("Dismiss")
                                        .text_size(px(11.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(move || pal().text_muted),
                                ),
                        ),
                )
            },
        )
    };

    view()
        .flex_1()
        .flex_row()
        .w_full()
        .h_full()
        .bg(move || pal().canvas)
        .text_color(move || pal().text_primary)
        .child(when(sidebar_visible, sidebar))
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .h_full()
                .flex_col()
                .child(top_bar())
                .child(login_panel())
                .child(history_panel())
                .child(when(move || !has_turns(), welcome))
                .child(when(has_turns, cards))
                .child(notice_bar())
                .child(composer()),
        )
}

/// Sidebar footer row: label on the left, optional hint on the right.
fn sidebar_nav_item(
    label: &'static str,
    hint: impl Fn() -> String + 'static,
    active: impl Fn() -> bool + Copy + 'static,
    on_click: impl Fn() + 'static,
) -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .justify_between()
        .px(px(8.0))
        .py(px(7.0))
        .rounded(px(8.0))
        .bg(move || {
            if active() {
                pal().accent_soft
            } else {
                pal().surface_subtle
            }
        })
        .hover(|s| s.bg(pal().surface_recessed))
        .cursor_pointer()
        .on_press(on_click)
        .child(when(
            move || !label.is_empty(),
            move || {
                text(label)
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(move || {
                        if active() {
                            pal().accent_text
                        } else {
                            pal().text_secondary
                        }
                    })
            },
        ))
        .child(
            text(hint)
                .text_size(px(11.0))
                .text_color(move || pal().text_muted),
        )
}

fn action_chip(
    id: &'static str,
    label: impl Fn() -> String + 'static,
    tone: impl Fn() -> bool + Copy + 'static,
    on_click: impl Fn() + 'static,
) -> impl IntoElement {
    view()
        .test_id(id)
        .role(AccessibilityRole::Button)
        .px(px(8.0))
        .py(px(3.5))
        .rounded(px(7.0))
        .hover(|s| s.bg(pal().surface_recessed))
        .cursor_pointer()
        .on_press(on_click)
        .child(
            text(label)
                .text_size(px(11.5))
                .font_weight(FontWeight::MEDIUM)
                .whitespace_nowrap()
                .text_color(move || {
                    if tone() {
                        pal().success
                    } else {
                        pal().text_secondary
                    }
                }),
        )
}

#[allow(clippy::too_many_arguments)]
fn channel_card(
    ch: Channel,
    columns: Signal<HashMap<Channel, ChannelColumn>>,
    focused_channel: Signal<Channel>,
    solo_mode: Signal<bool>,
    copied_turn: Signal<Option<(Channel, usize)>>,
    input_text: Signal<String>,
    answering: Signal<bool>,
    backend: Stored<BackendHandle>,
    retry_submit: Rc<dyn Fn(String)>,
) -> impl IntoElement {
    let is_focused = move || focused_channel.get() == ch;
    let col_state = move || col_of(columns, ch);

    view()
        .flex_1()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .rounded(px(14.0))
        .border_1()
        .border_color(move || {
            if is_focused() {
                pal().accent_border
            } else {
                pal().border
            }
        })
        .bg(move || pal().surface)
        .shadow_sm()
        .overflow_hidden()
        .on_press(move || focused_channel.set(ch))
        // Header
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .px(px(12.0))
                .py(px(9.0))
                .border_b_1()
                .border_color(move || pal().border_subtle)
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(5.0))
                        .min_w(px(0.0))
                        .flex_wrap()
                        .child(channel_badge(ch, 22.0))
                        .child(
                            text(ch.label())
                                .text_size(px(13.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .whitespace_nowrap()
                                .text_color(move || pal().text_primary),
                        )
                        .child(when(
                            move || col_state().status != ColumnStatus::Idle,
                            move || {
                                view()
                                    .px(px(7.0))
                                    .py(px(2.0))
                                    .rounded(px(999.0))
                                    .bg(move || pal().status_bg(col_state().status))
                                    .child(
                                        text(move || col_state().status_badge())
                                            .text_size(px(10.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .whitespace_nowrap()
                                            .text_color(move || {
                                                pal().status_text(col_state().status)
                                            }),
                                    )
                            },
                        )),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(4.0))
                        .child(when(
                            move || col_state().login_state == LoginState::NeedsLogin,
                            move || {
                                view()
                                    .px(px(8.0))
                                    .py(px(3.0))
                                    .rounded(px(7.0))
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
                        .child(
                            view()
                                .px(px(8.0))
                                .py(px(3.0))
                                .rounded(px(7.0))
                                .border_1()
                                .border_color(move || {
                                    if solo_mode.get() || is_focused() {
                                        pal().accent_border
                                    } else {
                                        pal().border
                                    }
                                })
                                .bg(move || {
                                    if solo_mode.get() {
                                        pal().accent_soft
                                    } else {
                                        pal().surface
                                    }
                                })
                                .hover(|s| s.bg(pal().surface_subtle))
                                .cursor_pointer()
                                .on_press(move || {
                                    focused_channel.set(ch);
                                    solo_mode.update(|v| *v = !*v);
                                })
                                .child(
                                    text(move || if solo_mode.get() { "All" } else { "Solo" })
                                        .text_size(px(11.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(move || {
                                            if solo_mode.get() {
                                                pal().accent_text
                                            } else {
                                                pal().text_secondary
                                            }
                                        }),
                                ),
                        ),
                ),
        )
        // Body
        .child(
            scroll()
                .test_id("desktop-answer-scroll")
                .flex_1()
                .min_h(px(0.0))
                .child(
                    view()
                        .flex_col()
                        .gap(px(18.0))
                        .px(px(16.0))
                        .py(px(14.0))
                        .child(each(
                            move || col_state().turns,
                            |t| t.id,
                            move |turn_sig, _| {
                                let is_streaming = move || {
                                    let col = col_state();
                                    col.status == ColumnStatus::Answering
                                        && col
                                            .turns
                                            .last()
                                            .is_some_and(|t| t.id == turn_sig.get().id)
                                };
                                view()
                                    .flex_col()
                                    .gap(px(10.0))
                                    // Question bubble, right aligned
                                    .child(
                                        view().flex_row().justify_end().child(
                                            view()
                                                .flex_col()
                                                .gap(px(6.0))
                                                .max_w(relative(0.92))
                                                .px(px(12.0))
                                                .py(px(8.0))
                                                .rounded(px(12.0))
                                                .bg(move || pal().user_bubble)
                                                .child(when(
                                                    move || !turn_sig.get().images.is_empty(),
                                                    move || {
                                                        attach::sent_images(
                                                            turn_sig.get().images,
                                                            72.0,
                                                        )
                                                    },
                                                ))
                                                .child(
                                                    text_view()
                                                        .markdown(move || {
                                                            Some(SharedString::from(
                                                                question_markdown(
                                                                    &turn_sig.get().question,
                                                                ),
                                                            ))
                                                        })
                                                        .text_size(px(13.5))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(move || pal().text_primary),
                                                ),
                                        ),
                                    )
                                    // Answer
                                    .child(when(
                                        move || {
                                            !split_follow_up_prompts(&turn_sig.get().markdown)
                                                .0
                                                .is_empty()
                                        },
                                        move || {
                                            text_view()
                                                .render_code_block(|code: &CodeBlock| {
                                                    wrapping_code_block(code.clone())
                                                })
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
                                                .line_height(px(21.5))
                                                .text_color(move || pal().text_primary)
                                        },
                                    ))
                                    .child(when(
                                        move || {
                                            turn_sig.get().markdown.is_empty()
                                                && turn_sig.get().error.is_none()
                                                && is_streaming()
                                        },
                                        move || {
                                            view()
                                                .flex_row()
                                                .items_center()
                                                .gap(px(6.0))
                                                .child(
                                                    view()
                                                        .w(px(7.0))
                                                        .h(px(7.0))
                                                        .rounded(px(999.0))
                                                        .bg(move || pal().accent),
                                                )
                                                .child(
                                                    text("Thinking…")
                                                        .text_size(px(12.5))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(move || pal().accent_text),
                                                )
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
                                                        turn_sig.get().error.unwrap_or_default()
                                                    })
                                                    .text_size(px(12.5))
                                                    .text_color(move || pal().danger),
                                                )
                                        },
                                    ))
                                    .child(when(
                                        move || {
                                            !is_streaming()
                                                && !split_follow_up_prompts(
                                                    &turn_sig.get().markdown,
                                                )
                                                .0
                                                .trim()
                                                .is_empty()
                                        },
                                        move || {
                                            let key = (ch, turn_sig.get().id);
                                            let is_copied = move || copied_turn.get() == Some(key);
                                            action_chip(
                                                "desktop-answer-copy",
                                                move || {
                                                    if is_copied() {
                                                        "✓ Copied".into()
                                                    } else {
                                                        "Copy".into()
                                                    }
                                                },
                                                is_copied,
                                                move || {
                                                    let text = split_follow_up_prompts(
                                                        &turn_sig.get().markdown,
                                                    )
                                                    .0;
                                                    crate::copy_answer(text, key, copied_turn);
                                                },
                                            )
                                        },
                                    ))
                                    // Follow-ups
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
                                                .pt(px(4.0))
                                                .child(
                                                    text("相关问题")
                                                        .text_size(px(11.0))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(move || pal().text_muted),
                                                )
                                                .child(
                                                    view()
                                                        .flex_col()
                                                        .items_start()
                                                        .gap(px(6.0))
                                                        .child(each(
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
                                                                    .flex_row()
                                                                    .items_center()
                                                                    .gap(px(6.0))
                                                                    .px(px(10.0))
                                                                    .py(px(5.0))
                                                                    .rounded(px(9.0))
                                                                    .border_1()
                                                                    .border_color(move || {
                                                                        pal().border
                                                                    })
                                                                    .bg(move || pal().surface)
                                                                    .hover(|s| {
                                                                        s.bg(pal().surface_subtle)
                                                                    })
                                                                    .cursor_pointer()
                                                                    .on_press(move || {
                                                                        input_text
                                                                            .set(prompt_sig.get());
                                                                    })
                                                                    .child(
                                                                        text(move || {
                                                                            prompt_sig.get()
                                                                        })
                                                                        .text_size(px(12.0))
                                                                        .text_color(move || {
                                                                            pal().text_secondary
                                                                        }),
                                                                    )
                                                            },
                                                        )),
                                                )
                                        },
                                    ))
                            },
                        )),
                ),
        )
        // Unified action bar
        .child(when(
            move || !col_state().turns.is_empty(),
            move || {
                let retry_submit = retry_submit.clone();
                view()
                    .flex_row()
                    .items_center()
                    .gap(px(2.0))
                    .px(px(8.0))
                    .py(px(5.0))
                    .border_t_1()
                    .border_color(move || pal().border_subtle)
                    .child(action_chip(
                        "desktop-answer-retry",
                        move || "Retry".to_string(),
                        move || false,
                        move || {
                            if answering.get() {
                                return;
                            }
                            if let Some(q) = col_state().turns.last().map(|t| t.question.clone()) {
                                retry_submit(q);
                            }
                        },
                    ))
            },
        ))
}
