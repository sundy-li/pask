//! Desktop chat navigation and the two-row message composer.

use std::rc::Rc;

use nsh_base::input;
use nsh_core::element::{ElementRef, ImageSrc};
use nsh_core::prelude::*;
use pask_cli::{Channel, Image};

use crate::{attach, pal, toolbar_btn};

pub(crate) const SIDEBAR_WIDTH: f32 = 208.0;

const PANEL_ICON: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round"><rect x="3" y="4" width="18" height="16" rx="3"/><path d="M9 4v16"/></svg>"#;
const PLUS_ICON: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round"><circle cx="12" cy="12" r="8.5"/><path d="M12 8.5v7m-3.5-3.5h7"/></svg>"#;
const SEND_ICON: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M12 19V5m-6 6 6-6 6 6"/></svg>"#;
const STOP_ICON: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="6" y="6" width="12" height="12" rx="2" fill="currentColor"/></svg>"#;

fn icon<C: Fn() -> Rgba + 'static>(markup: &str, side: f32, color: C) -> impl IntoElement + use<C> {
    svg(ImageSrc::svg_markup(markup))
        .w(px(side))
        .h(px(side))
        .flex_shrink_0()
        .text_color(color)
}

pub(crate) fn sidebar_toggle(open: Signal<bool>) -> impl IntoElement {
    view()
        .test_id("desktop-sidebar-toggle")
        .role(AccessibilityRole::Button)
        .label(move || {
            if open.get() {
                "Hide sidebar"
            } else {
                "Show sidebar"
            }
        })
        .w(px(34.0))
        .h(px(34.0))
        .flex_shrink_0()
        .rounded(px(8.0))
        .items_center()
        .justify_center()
        .hover(|s| s.opacity(0.75))
        .cursor_pointer()
        .on_press(move || open.update(|v| *v = !*v))
        .child(icon(PANEL_ICON, 18.0, || pal().text_secondary))
}

pub(crate) fn sidebar(
    history: Signal<Vec<String>>,
    input_text: Signal<String>,
    input_ref: ElementRef,
    reset: Rc<dyn Fn()>,
) -> impl IntoElement {
    view()
        .test_id("desktop-sidebar")
        .w(px(SIDEBAR_WIDTH))
        .flex_shrink_0()
        .min_h(px(0.0))
        .flex_col()
        .gap(px(16.0))
        .p(px(12.0))
        .border_r_1()
        .border_color(|| pal().border)
        .bg(|| pal().surface_subtle)
        .child(
            text("pask")
                .px(px(8.0))
                .pt(px(4.0))
                .text_size(px(20.0))
                .font_weight(FontWeight::BOLD)
                .text_color(|| pal().text_primary),
        )
        .child(
            view()
                .test_id("desktop-new-chat")
                .role(AccessibilityRole::Button)
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .h(px(38.0))
                .px(px(10.0))
                .rounded(px(10.0))
                .bg(|| pal().surface)
                .hover(|s| s.opacity(0.8))
                .cursor_pointer()
                .on_press(move || {
                    reset();
                    input_ref.focus();
                })
                .child(icon(PLUS_ICON, 19.0, || pal().text_primary))
                .child(
                    text("New Chat")
                        .text_size(px(13.0))
                        .font_weight(FontWeight::SEMIBOLD),
                ),
        )
        .child(
            view()
                .flex_1()
                .min_h(px(0.0))
                .flex_col()
                .gap(px(8.0))
                .child(
                    text("Recent Questions")
                        .px(px(8.0))
                        .text_size(px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(|| pal().text_secondary),
                )
                .child(when(
                    move || history.get().is_empty(),
                    || {
                        text("Questions you send will appear here.")
                            .px(px(8.0))
                            .text_size(px(12.0))
                            .text_color(|| pal().text_secondary)
                    },
                ))
                .child(scroll().flex_1().min_h(px(0.0)).child(
                    view().flex_col().gap(px(2.0)).child(each(
                        move || {
                            history
                                .get()
                                .into_iter()
                                .enumerate()
                                .rev()
                                .collect::<Vec<_>>()
                        },
                        |(index, _)| *index,
                        move |entry, _| {
                            let question = move || entry.get().1;
                            view()
                                .test_id("desktop-recent-question")
                                .role(AccessibilityRole::Button)
                                .label(question)
                                .min_w(px(0.0))
                                .px(px(8.0))
                                .py(px(8.0))
                                .rounded(px(8.0))
                                .bg(move || {
                                    if input_text.get() == question() {
                                        pal().surface_recessed
                                    } else {
                                        pal().surface_subtle
                                    }
                                })
                                .hover(|s| s.bg(pal().surface_recessed))
                                .cursor_pointer()
                                .on_press(move || {
                                    input_text.set(question());
                                    input_ref.focus();
                                })
                                .child(text(question).truncate().text_size(px(13.0)))
                        },
                    )),
                )),
        )
}

pub(crate) struct Composer {
    pub input_text: Signal<String>,
    pub input_ref: ElementRef,
    pub attachments: Signal<Vec<Image>>,
    pub notice: Signal<Option<String>>,
    pub answering: Signal<bool>,
    pub solo: Signal<bool>,
    pub channels: Memo<Vec<Channel>>,
    pub submit: Rc<dyn Fn(String)>,
    pub stop: Rc<dyn Fn()>,
}

impl Composer {
    pub fn render(self) -> impl IntoElement {
        let Self {
            input_text,
            input_ref,
            attachments,
            notice,
            answering,
            solo,
            channels,
            submit,
            stop,
        } = self;
        let submit_from_input = submit.clone();
        let can_send = move || !input_text.get().trim().is_empty();
        view()
            .flex_shrink_0()
            .items_center()
            .flex_col()
            .gap(px(8.0))
            .px(px(16.0))
            .pt(px(4.0))
            .pb(px(10.0))
            .child(
                view()
                    .test_id("desktop-composer")
                    .w_full()
                    .max_w(px(880.0))
                    .flex_col()
                    .gap(px(4.0))
                    .px(px(10.0))
                    .pt(px(10.0))
                    .pb(px(7.0))
                    .rounded(px(22.0))
                    .border_1()
                    .border_color(|| pal().border)
                    .bg(|| pal().surface)
                    .shadow_sm()
                    .child(attach::preview_strip(attachments))
                    .child(
                        view().px(px(6.0)).child(
                            input()
                                .test_id("question-input")
                                .element_ref(&input_ref)
                                .min_h(px(40.0))
                                .max_h(px(120.0))
                                .multiline(true)
                                .submit_behavior(SubmitBehavior::Submit)
                                .value(input_text)
                                .placeholder("Ask your selected channels…")
                                .text_size(px(15.0))
                                .text_color(|| pal().text_primary)
                                .on_change(move |val: &str| input_text.set(val.to_string()))
                                .on_submit(move |val: &str| submit_from_input(val.to_string())),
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
                                    attach::image_button("image-button", attachments, notice, 36.0)
                                },
                            ))
                            .child(toolbar_btn(
                                move || {
                                    if solo.get() {
                                        "All Columns".into()
                                    } else {
                                        "Solo".into()
                                    }
                                },
                                move || solo.get(),
                                move || solo.update(|v| *v = !*v),
                            ))
                            .child(
                                text(move || {
                                    let channels = channels.get();
                                    if channels.len() == 1 {
                                        channels[0].label().to_string()
                                    } else {
                                        format!("{} channels active", channels.len())
                                    }
                                })
                                .flex_1()
                                .truncate()
                                .text_size(px(12.0))
                                .text_color(|| pal().text_secondary),
                            )
                            .child(
                                view()
                                    .test_id("desktop-send")
                                    .role(AccessibilityRole::Button)
                                    .label(move || if answering.get() { "Stop" } else { "Ask" })
                                    .w(px(36.0))
                                    .h(px(36.0))
                                    .flex_shrink_0()
                                    .rounded(px(999.0))
                                    .items_center()
                                    .justify_center()
                                    .bg(move || {
                                        if answering.get() || can_send() {
                                            pal().send_bg
                                        } else {
                                            pal().surface_recessed
                                        }
                                    })
                                    .disabled(move || !answering.get() && !can_send())
                                    .cursor_pointer()
                                    .on_press(move || {
                                        if answering.get() {
                                            stop();
                                        } else if can_send() {
                                            submit(input_text.get());
                                        }
                                    })
                                    .child(dynamic(move || {
                                        let color = move || {
                                            if answering.get() || can_send() {
                                                pal().send_fg
                                            } else {
                                                pal().text_muted
                                            }
                                        };
                                        icon(
                                            if answering.get() {
                                                STOP_ICON
                                            } else {
                                                SEND_ICON
                                            },
                                            20.0,
                                            color,
                                        )
                                    })),
                            ),
                    ),
            )
            .child(
                text(move || {
                    if answering.get() {
                        "Streaming responses… · Esc to stop"
                    } else {
                        "Enter to send · Shift+Enter for a new line"
                    }
                })
                .text_size(px(11.0))
                .text_color(|| pal().text_secondary),
            )
    }
}
