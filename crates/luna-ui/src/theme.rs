use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{App, Hsla, rgb, rgba};

/// Monochrome Void & Obsidian palette matching original Luna (v2.0.3).
/// Pure void black canvas with dark charcoal panels, crisp 1px white hairlines,
/// and monochrome white primary accents so video previews remain color-accurate.
pub struct ObsidianPalette;

impl ObsidianPalette {
    pub fn bg_void() -> Hsla {
        rgb(0x050507).into()
    }

    pub fn bg_base() -> Hsla {
        rgb(0x0a0a0c).into()
    }

    pub fn bg_surface() -> Hsla {
        rgb(0x111113).into()
    }

    pub fn bg_card() -> Hsla {
        rgb(0x141416).into()
    }

    pub fn bg_elevated() -> Hsla {
        rgb(0x1c1c1f).into()
    }

    pub fn bg_hover() -> Hsla {
        rgb(0x252529).into()
    }

    pub fn pill_track() -> Hsla {
        rgb(0x202022).into()
    }

    pub fn pill_active() -> Hsla {
        rgb(0x454549).into()
    }

    pub fn border_subtle() -> Hsla {
        rgba(0xffffff17).into()
    }

    pub fn border_strong() -> Hsla {
        rgba(0xffffff2e).into()
    }

    pub fn border_top_glass() -> Hsla {
        rgba(0xffffff38).into()
    }

    pub fn text_primary() -> Hsla {
        rgb(0xffffff).into()
    }

    pub fn text_secondary() -> Hsla {
        rgb(0xa1a1aa).into()
    }

    pub fn text_muted() -> Hsla {
        rgb(0x7c7c85).into()
    }

    /// Primary action surface in original Luna is crisp monochrome white/silver.
    pub fn white_cta() -> Hsla {
        rgb(0xffffff).into()
    }

    pub fn white_cta_text() -> Hsla {
        rgb(0x09090b).into()
    }

    /// Semantic status colors (used strictly for real status indicators and platform marks).
    pub fn accent() -> Hsla {
        rgb(0x10b981).into()
    }

    pub fn accent_text() -> Hsla {
        rgb(0x34d399).into()
    }

    pub fn accent_surface() -> Hsla {
        rgb(0x064e3b).into()
    }

    pub fn danger() -> Hsla {
        rgb(0xef4444).into()
    }

    pub fn danger_text() -> Hsla {
        rgb(0xf87171).into()
    }

    pub fn danger_surface() -> Hsla {
        rgb(0x3b1214).into()
    }

    pub fn warning_text() -> Hsla {
        rgb(0xf59e0b).into()
    }

    pub fn youtube_red() -> Hsla {
        rgb(0xef4444).into()
    }

    pub fn audio_amber() -> Hsla {
        rgb(0xf59e0b).into()
    }

    pub fn instagram_rose() -> Hsla {
        rgb(0xec4899).into()
    }
}

pub fn apply_luna_obsidian_theme(cx: &mut App) {
    Theme::change(ThemeMode::Dark, None, cx);
    let theme = Theme::global_mut(cx);
    theme.colors.background = ObsidianPalette::bg_void().into();
    theme.colors.foreground = ObsidianPalette::text_primary().into();
    theme.colors.secondary = ObsidianPalette::bg_elevated().into();
    theme.colors.secondary_foreground = ObsidianPalette::text_primary().into();
    theme.colors.muted = ObsidianPalette::bg_surface().into();
    theme.colors.muted_foreground = ObsidianPalette::text_secondary().into();
    theme.colors.border = ObsidianPalette::border_subtle().into();
    theme.colors.input = ObsidianPalette::border_strong().into();
    theme.colors.ring = rgba(0xffffff55).into();
    theme.colors.primary = ObsidianPalette::white_cta().into();
    theme.colors.primary_foreground = ObsidianPalette::white_cta_text().into();
    theme.colors.title_bar = ObsidianPalette::bg_void().into();
    theme.colors.title_bar_border = ObsidianPalette::bg_void().into();
    theme.colors.accent = ObsidianPalette::bg_elevated().into();
    theme.colors.accent_foreground = ObsidianPalette::text_primary().into();
}
