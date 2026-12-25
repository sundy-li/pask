//! Semantic light and dark color tokens for pask-gui.
//!
//! Designed around a 3-tier surface hierarchy (canvas -> elevated surface ->
//! subtle/recessed surface) with WCAG AA (>= 4.5:1) text contrast in both
//! light and dark appearances.

use nsh_core::prelude::{Rgba, rgb};
use pask_cli::LoginState;

use crate::state::ColumnStatus;

#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub canvas: Rgba,
    pub surface: Rgba,
    pub surface_subtle: Rgba,
    pub surface_recessed: Rgba,
    pub border: Rgba,
    pub border_subtle: Rgba,
    pub border_strong: Rgba,
    pub text_primary: Rgba,
    pub text_secondary: Rgba,
    pub text_muted: Rgba,
    pub accent: Rgba,
    pub accent_soft: Rgba,
    pub accent_border: Rgba,
    pub accent_text: Rgba,
    pub success: Rgba,
    pub success_soft: Rgba,
    pub success_dot: Rgba,
    pub warning: Rgba,
    pub warning_soft: Rgba,
    pub warning_dot: Rgba,
    pub danger: Rgba,
    pub danger_soft: Rgba,
    pub danger_border: Rgba,
    pub danger_dot: Rgba,
    /// Right-aligned user message bubble (Yuanbao-style soft gray).
    pub user_bubble: Rgba,
    /// Fill of the circular send / stop button.
    pub send_bg: Rgba,
    /// Glyph on the send / stop button.
    pub send_fg: Rgba,
}

impl Palette {
    pub const fn light() -> Self {
        Self {
            canvas: rgb(0xf7f8fa),
            surface: rgb(0xffffff),
            surface_subtle: rgb(0xf3f4f6),
            surface_recessed: rgb(0xeeeff2),
            border: rgb(0xe8eaee),
            border_subtle: rgb(0xf0f1f4),
            border_strong: rgb(0xd9dce2),
            text_primary: rgb(0x1a1a1a),
            text_secondary: rgb(0x4b5563),
            text_muted: rgb(0x8a8f99),
            accent: rgb(0x4f46e5),
            accent_soft: rgb(0xeef2ff),
            accent_border: rgb(0xa5b4fc),
            accent_text: rgb(0x4338ca),
            success: rgb(0x15803d),
            success_soft: rgb(0xecfdf5),
            success_dot: rgb(0x16a34a),
            warning: rgb(0xb45309),
            warning_soft: rgb(0xfffbeb),
            warning_dot: rgb(0xd97706),
            danger: rgb(0xdc2626),
            danger_soft: rgb(0xfef2f2),
            danger_border: rgb(0xfecaca),
            danger_dot: rgb(0xdc2626),
            user_bubble: rgb(0xeff0f3),
            send_bg: rgb(0x18181b),
            send_fg: rgb(0xffffff),
        }
    }

    pub const fn dark() -> Self {
        Self {
            canvas: rgb(0x0f1115),
            surface: rgb(0x1a1d24),
            surface_subtle: rgb(0x1c232d),
            surface_recessed: rgb(0x212936),
            border: rgb(0x2b3442),
            border_subtle: rgb(0x232b37),
            border_strong: rgb(0x3b4758),
            text_primary: rgb(0xf1f5f9),
            text_secondary: rgb(0xcbd5e1),
            text_muted: rgb(0x94a3b8),
            accent: rgb(0x6366f1),
            accent_soft: rgb(0x1e1b4b),
            accent_border: rgb(0x4f46e5),
            accent_text: rgb(0xc7d2fe),
            success: rgb(0x4ade80),
            success_soft: rgb(0x052e16),
            success_dot: rgb(0x22c55e),
            warning: rgb(0xfbbf24),
            warning_soft: rgb(0x451a03),
            warning_dot: rgb(0xf59e0b),
            danger: rgb(0xf87171),
            danger_soft: rgb(0x450a0a),
            danger_border: rgb(0x7f1d1d),
            danger_dot: rgb(0xef4444),
            user_bubble: rgb(0x262a33),
            send_bg: rgb(0xf3f4f6),
            send_fg: rgb(0x18181b),
        }
    }

    pub const fn for_dark(is_dark: bool) -> Self {
        if is_dark { Self::dark() } else { Self::light() }
    }

    pub const fn login_dot(&self, state: LoginState) -> Rgba {
        match state {
            LoginState::NoLoginNeeded | LoginState::LoggedIn => self.success_dot,
            LoginState::Guest => self.warning_dot,
            LoginState::NeedsLogin => self.danger_dot,
        }
    }

    pub const fn login_soft(&self, state: LoginState) -> Rgba {
        match state {
            LoginState::NoLoginNeeded | LoginState::LoggedIn => self.success_soft,
            LoginState::Guest => self.warning_soft,
            LoginState::NeedsLogin => self.danger_soft,
        }
    }

    pub const fn status_text(&self, status: ColumnStatus) -> Rgba {
        match status {
            ColumnStatus::Done => self.success,
            ColumnStatus::Answering => self.accent_text,
            ColumnStatus::Error => self.danger,
            ColumnStatus::Stopped => self.warning,
            ColumnStatus::Idle => self.text_muted,
        }
    }

    pub const fn status_bg(&self, status: ColumnStatus) -> Rgba {
        match status {
            ColumnStatus::Done => self.success_soft,
            ColumnStatus::Answering => self.accent_soft,
            ColumnStatus::Error => self.danger_soft,
            ColumnStatus::Stopped => self.warning_soft,
            ColumnStatus::Idle => self.surface_recessed,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn light_and_dark_palettes_have_distinct_surface_tiers() {
        let light = Palette::light();
        assert_ne!(light.canvas, light.surface);
        assert_ne!(light.surface, light.surface_subtle);

        let dark = Palette::dark();
        assert_ne!(dark.canvas, dark.surface);
        assert_ne!(dark.surface, dark.surface_subtle);
        assert_ne!(light.canvas, dark.canvas);
    }
}
