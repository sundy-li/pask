//! Pure state types and helpers for pask-gui.

use pask_cli::{Channel, LoginState};

/// Execution status of a channel column for the latest question.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ColumnStatus {
    Idle,
    Answering,
    Done,
    Error,
    Stopped,
}

/// One question/answer turn inside a channel column.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TurnEntry {
    pub id: usize,
    pub question: String,
    pub markdown: String,
    pub error: Option<String>,
    pub sources: Option<String>,
    pub related: Vec<String>,
    /// The images sent with the question, as `data:` URIs for the thumbnails.
    #[serde(skip)]
    pub images: Vec<String>,
}

/// Complete display state of one channel column.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChannelColumn {
    pub channel: Channel,
    pub status: ColumnStatus,
    pub first_ms: Option<u64>,
    pub total_ms: u64,
    pub turns: Vec<TurnEntry>,
    pub login_state: LoginState,
}

impl ChannelColumn {
    pub fn new(channel: Channel, login_state: LoginState) -> Self {
        Self {
            channel,
            status: ColumnStatus::Idle,
            first_ms: None,
            total_ms: 0,
            turns: Vec::new(),
            login_state,
        }
    }

    /// Formats the status glyph and timing string shown in the column header,
    /// matching pask TUI's "✓ first 1.2s · total 3.4s" style.
    pub fn status_badge(&self) -> String {
        let icon = match self.status {
            ColumnStatus::Idle => return String::new(),
            ColumnStatus::Answering => "…",
            ColumnStatus::Done => "✓",
            ColumnStatus::Error => "✗",
            ColumnStatus::Stopped => "■",
        };
        let total = format_secs(self.total_ms);
        match self.first_ms {
            Some(first) if self.status == ColumnStatus::Done => {
                format!("{icon} first {} · total {total}", format_secs(first))
            }
            _ => format!("{icon} {total}"),
        }
    }

    /// Latest answer markdown (used by the column Copy button).
    pub fn latest_markdown(&self) -> Option<&str> {
        self.turns
            .iter()
            .rev()
            .find(|t| !t.markdown.trim().is_empty())
            .map(|t| t.markdown.as_str())
    }
}

/// Formats milliseconds as 0.4s / 12.3s.
pub fn format_secs(ms: u64) -> String {
    format!("{:.1}s", ms as f64 / 1000.0)
}

/// Theme preference cycled by the toolbar button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeMode {
    System,
    Light,
    Dark,
}

impl ThemeMode {
    pub fn next(self) -> Self {
        match self {
            ThemeMode::System => ThemeMode::Light,
            ThemeMode::Light => ThemeMode::Dark,
            ThemeMode::Dark => ThemeMode::System,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ThemeMode::System => "Theme: Auto",
            ThemeMode::Light => "Theme: Light",
            ThemeMode::Dark => "Theme: Dark",
        }
    }
}

/// Short label for a channel's login status.
pub fn login_state_label(state: LoginState) -> &'static str {
    match state {
        LoginState::NoLoginNeeded => "Ready",
        LoginState::LoggedIn => "Logged in",
        LoginState::Guest => "Guest",
        LoginState::NeedsLogin => "Login needed",
    }
}

/// Toggles ch inside selected while keeping at least one channel selected
/// and preserving Channel::ALL display order.
pub fn toggle_channel(selected: &[Channel], ch: Channel) -> Vec<Channel> {
    let mut next: Vec<Channel> = selected.to_vec();
    if let Some(pos) = next.iter().position(|&c| c == ch) {
        if next.len() > 1 {
            next.remove(pos);
        }
    } else {
        next.push(ch);
    }
    Channel::ALL
        .iter()
        .copied()
        .filter(|c| next.contains(c))
        .collect()
}

/// Moves focus to the next or previous channel in visible.
pub fn cycle_focus(visible: &[Channel], current: Channel, forward: bool) -> Channel {
    if visible.is_empty() {
        return current;
    }
    let idx = visible.iter().position(|&c| c == current).unwrap_or(0);
    let next_idx = if forward {
        (idx + 1) % visible.len()
    } else {
        (idx + visible.len() - 1) % visible.len()
    };
    visible[next_idx]
}

/// Responsive layout mode for pask-gui.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayoutMode {
    Desktop,
    Mobile,
}

/// Active reading tab in mobile / Android layout (inspired by 群问 multi-AI mobile UX).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MobileTab {
    /// Stacked overview comparing all selected channels' answers in one scroll.
    Compare,
    /// Full-width reading view focused on a single channel.
    Channel(Channel),
}

/// Breakpoint below which pask-gui automatically switches to mobile layout.
pub const MOBILE_BREAKPOINT_PT: f32 = 720.0;

/// Resolves whether to show the Desktop or Mobile layout.
///
/// Precedence:
/// 1. Explicit `PASK_GUI_LAYOUT` override (`"mobile"` or `"desktop"`)
/// 2. Mobile OS (`Os::Android` / `Os::Ios`)
/// 3. Narrow viewport width (< `MOBILE_BREAKPOINT_PT`)
pub fn resolve_layout_mode(
    env_override: Option<&str>,
    is_mobile_os: bool,
    window_width_pt: f32,
) -> LayoutMode {
    if let Some(raw) = env_override {
        match raw.trim().to_ascii_lowercase().as_str() {
            "mobile" | "android" | "phone" => return LayoutMode::Mobile,
            "desktop" => return LayoutMode::Desktop,
            _ => {}
        }
    }
    if is_mobile_os || (window_width_pt > 0.0 && window_width_pt < MOBILE_BREAKPOINT_PT) {
        LayoutMode::Mobile
    } else {
        LayoutMode::Desktop
    }
}

/// Compact Chinese theme label for mobile top bar.
pub fn mobile_theme_label(mode: ThemeMode) -> &'static str {
    match mode {
        ThemeMode::System => "自动",
        ThemeMode::Light => "浅色",
        ThemeMode::Dark => "深色",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggle_preserves_order_and_keeps_at_least_one() {
        let sel = vec![Channel::Qq, Channel::Metaso];
        let added = toggle_channel(&sel, Channel::Doubao);
        assert_eq!(added, vec![Channel::Qq, Channel::Metaso, Channel::Doubao]);
        let removed = toggle_channel(&added, Channel::Metaso);
        assert_eq!(removed, vec![Channel::Qq, Channel::Doubao]);
        let one = toggle_channel(&[Channel::Qq], Channel::Qq);
        assert_eq!(one, vec![Channel::Qq]);
    }

    #[test]
    fn status_badge_matches_tui_format() {
        let mut col = ChannelColumn::new(Channel::Qq, LoginState::NoLoginNeeded);
        assert_eq!(col.status_badge(), "");
        col.status = ColumnStatus::Answering;
        col.total_ms = 1200;
        assert_eq!(col.status_badge(), "… 1.2s");
        col.status = ColumnStatus::Done;
        col.first_ms = Some(450);
        col.total_ms = 2300;
        assert_eq!(col.status_badge(), "✓ first 0.5s · total 2.3s");
        col.status = ColumnStatus::Stopped;
        assert_eq!(col.status_badge(), "■ 2.3s");
    }

    #[test]
    fn cycle_focus_wraps() {
        let vis = vec![Channel::Qq, Channel::Metaso, Channel::Glm];
        assert_eq!(cycle_focus(&vis, Channel::Qq, true), Channel::Metaso);
        assert_eq!(cycle_focus(&vis, Channel::Glm, true), Channel::Qq);
        assert_eq!(cycle_focus(&vis, Channel::Qq, false), Channel::Glm);
    }
}

const FOLLOW_UP_OPEN: &str = "<follow_up_prompt>";
const FOLLOW_UP_CLOSE: &str = "</follow_up_prompt>";

/// Splits 元宝's inline follow-up suggestions out of an answer.
///
/// 元宝 sometimes writes a suggested next question into the answer text as
/// "<follow_up_prompt>…</follow_up_prompt>". The shared channel code passes that
/// text through unchanged, so the TUI and CLI show the tags as written. The GUI
/// removes the tags and returns the suggestions, which are listed with the
/// related questions instead. While an answer streams, an opening tag whose
/// closing tag has not arrived yet hides the rest of the text until it does.
pub fn split_follow_up_prompts(text: &str) -> (String, Vec<String>) {
    // Tolerate the HTML-escaped spelling as well.
    let text = text
        .replace("&lt;follow_up_prompt&gt;", FOLLOW_UP_OPEN)
        .replace("&lt;/follow_up_prompt&gt;", FOLLOW_UP_CLOSE);
    // A closing tag broken by a line wrap shows as "</" then "follow_up_prompt>".
    let text = text
        .replace("</\nfollow_up_prompt>", FOLLOW_UP_CLOSE)
        .replace("</\r\nfollow_up_prompt>", FOLLOW_UP_CLOSE);
    if !text.contains("follow_up_prompt") && !text.contains("</") {
        return (text, Vec::new());
    }
    let mut body = String::with_capacity(text.len());
    let mut prompts = Vec::new();
    let mut rest = text.as_str();
    while let Some(start) = rest.find(FOLLOW_UP_OPEN) {
        body.push_str(&rest[..start]);
        let after_open = &rest[start + FOLLOW_UP_OPEN.len()..];
        match after_open.find(FOLLOW_UP_CLOSE) {
            Some(end) => {
                let prompt = after_open[..end].trim();
                if !prompt.is_empty() {
                    prompts.push(prompt.to_string());
                }
                rest = &after_open[end + FOLLOW_UP_CLOSE.len()..];
            }
            None => rest = "",
        }
    }
    body.push_str(rest);
    let body = body.replace(FOLLOW_UP_CLOSE, "");
    // A closing tag broken by a line wrap shows as "</" then "follow_up_prompt>".
    let body = body
        .replace("</\nfollow_up_prompt>", "")
        .replace("</\r\nfollow_up_prompt>", "");
    let body = body
        .lines()
        .filter(|l| {
            let t = l.trim();
            !matches!(
                t,
                "follow_up_prompt>"
                    | "/follow_up_prompt>"
                    | "<follow_up_prompt"
                    | "</follow_up_prompt"
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    (body.trim_end().to_string(), prompts)
}

/// The related questions shown under an answer: the channel's own list, then
/// any follow-up prompts that were written into the answer text.
pub fn merge_related(related: &[String], prompts: Vec<String>) -> Vec<String> {
    let mut out = related.to_vec();
    for p in prompts {
        if !out.contains(&p) {
            out.push(p);
        }
    }
    out
}

/// A question as inline Markdown for the question band. Line breaks are kept,
/// and block markers at the start of a line ("#", "-", ">", "1.") are escaped so
/// a question never turns into a heading or a list, while inline code, bold and
/// italic render as they do in the answers.
pub fn question_markdown(question: &str) -> String {
    question
        .lines()
        .map(|line| {
            let trimmed = line.trim_start();
            let indent = &line[..line.len() - trimmed.len()];
            let ordered = trimmed.find(['.', ')']).filter(|&i| {
                i > 0
                    && trimmed[..i].chars().all(|c| c.is_ascii_digit())
                    && trimmed[i + 1..].starts_with(' ')
            });
            if let Some(i) = ordered {
                return format!("{indent}{}\\{}", &trimmed[..i], &trimmed[i..]);
            }
            let block = ["#", ">", "- ", "* ", "+ ", "---"]
                .iter()
                .any(|m| trimmed.starts_with(m));
            if block {
                format!("{indent}\\{trimmed}")
            } else {
                line.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("  \n")
}

#[cfg(test)]
mod follow_up_tests {
    use super::*;

    #[test]
    fn strips_follow_up_prompt_tags_and_keeps_the_suggestion() {
        let text =
            "回答正文。\n\n<follow_up_prompt>需要我顺带把三者的关系串起来吗？</follow_up_prompt>\n";
        let (body, prompts) = split_follow_up_prompts(text);
        assert_eq!(body, "回答正文。");
        assert_eq!(prompts, vec!["需要我顺带把三者的关系串起来吗？"]);
    }

    #[test]
    fn strips_wrapped_and_escaped_tags() {
        let (body, prompts) =
            split_follow_up_prompts("正文\n<follow_up_prompt>问题？</\nfollow_up_prompt>");
        assert_eq!(body, "正文");
        assert_eq!(prompts, vec!["问题？"]);
        let (body, prompts) = split_follow_up_prompts(
            "正文\n&lt;follow_up_prompt&gt;问题？&lt;/follow_up_prompt&gt;",
        );
        assert_eq!(body, "正文");
        assert_eq!(prompts, vec!["问题？"]);
        let (body, _) = split_follow_up_prompts("正文\n</\nfollow_up_prompt>");
        assert_eq!(body, "正文");
    }

    #[test]
    fn hides_an_unclosed_prompt_while_streaming() {
        let (body, prompts) = split_follow_up_prompts("正文\n<follow_up_prompt>需要我");
        assert_eq!(body, "正文");
        assert!(prompts.is_empty());
        let (body, prompts) = split_follow_up_prompts("普通 **回答**");
        assert_eq!(body, "普通 **回答**");
        assert!(prompts.is_empty());
    }

    #[test]
    fn merges_prompts_into_related_without_duplicates() {
        let related = vec!["a".to_string()];
        assert_eq!(
            merge_related(&related, vec!["b".into(), "a".into()]),
            vec!["a", "b"]
        );
    }

    #[test]
    fn question_markdown_keeps_inline_markup_and_escapes_blocks() {
        assert_eq!(
            question_markdown("用 Rust 写一个 `quickselect` 算法"),
            "用 Rust 写一个 `quickselect` 算法"
        );
        assert_eq!(question_markdown("# 标题?"), "\\# 标题?");
        assert_eq!(question_markdown("1. 第一"), "1\\. 第一");
        assert_eq!(question_markdown("a\nb"), "a  \nb");
    }

    #[test]
    fn resolve_layout_mode_respects_override_os_and_width() {
        assert_eq!(
            resolve_layout_mode(Some("mobile"), false, 1280.0),
            LayoutMode::Mobile
        );
        assert_eq!(
            resolve_layout_mode(Some("desktop"), true, 412.0),
            LayoutMode::Desktop
        );
        assert_eq!(resolve_layout_mode(None, true, 1280.0), LayoutMode::Mobile);
        assert_eq!(resolve_layout_mode(None, false, 412.0), LayoutMode::Mobile);
        assert_eq!(resolve_layout_mode(None, false, 719.0), LayoutMode::Mobile);
        assert_eq!(resolve_layout_mode(None, false, 720.0), LayoutMode::Desktop);
        assert_eq!(
            resolve_layout_mode(None, false, 1280.0),
            LayoutMode::Desktop
        );
        // Zero width (before initial layout measurement) should not falsely flip desktop to mobile
        assert_eq!(resolve_layout_mode(None, false, 0.0), LayoutMode::Desktop);
    }
}
