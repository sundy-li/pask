//! Pure state types and helpers for pask-gui.

use pask_cli::{Channel, LoginState};

/// Execution status of a channel column for the latest question.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColumnStatus {
    Idle,
    Answering,
    Done,
    Error,
    Stopped,
}

/// One question/answer turn inside a channel column.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TurnEntry {
    pub id: usize,
    pub question: String,
    pub markdown: String,
    pub error: Option<String>,
    pub sources: Option<String>,
    pub related: Vec<String>,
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
