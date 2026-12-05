mod borders;
pub mod buttons;
pub mod colors;
pub mod containers;
pub mod inputs;
pub mod pick_lists;
mod radius;
pub mod spacing;

use iced::{Theme, border, theme::Palette, widget::progress_bar};

pub const TOOLTIP_TEXT_SIZE: f32 = 14.0;

pub fn disk_usage_bar(_: &Theme) -> progress_bar::Style {
    progress_bar::Style {
        background: colors::HIGHLIGHT.into(),
        bar: colors::PRIMARY.into(),
        border: border::rounded(2),
    }
}

pub fn theme() -> Theme {
    Theme::custom(
        "NixOS Update",
        Palette {
            background: colors::BG,
            text: colors::TEXT,
            primary: colors::PRIMARY,
            success: colors::SUCCESS,
            warning: colors::WARNING,
            danger: colors::DANGER,
        },
    )
}
