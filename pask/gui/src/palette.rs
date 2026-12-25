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
}

impl Palette {
    pub const fn light() -> Self {
        Self {
            canvas: rgb(0xf3f5f9),
            surface: rgb(0xffffff),
            surface_subtle: rgb(0xf8fafc),
            surface_recessed: rgb(0xf1f5f9),
            border: rgb(0xe2e8f0),
            border_subtle: rgb(0xedf2f7),
            border_strong: rgb(0xcbd5e1),
            text_primary: rgb(0x0f172a),
            text_secondary: rgb(0x475569),
            text_muted: rgb(0x64748b),
            accent: rgb(0x2563eb),
            accent_soft: rgb(0xeff6ff),
            accent_border: rgb(0x93c5fd),
            accent_text: rgb(0x1d4ed8),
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
        }
    }

    pub const fn dark() -> Self {
        Self {
            canvas: rgb(0x0d1117),
            surface: rgb(0x161b22),
            surface_subtle: rgb(0x1c232d),
            surface_recessed: rgb(0x212936),
            border: rgb(0x2b3442),
            border_subtle: rgb(0x232b37),
            border_strong: rgb(0x3b4758),
            text_primary: rgb(0xf1f5f9),
            text_secondary: rgb(0xcbd5e1),
            text_muted: rgb(0x94a3b8),
            accent: rgb(0x3b82f6),
            accent_soft: rgb(0x172554),
            accent_border: rgb(0x2563eb),
            accent_text: rgb(0x93c5fd),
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
