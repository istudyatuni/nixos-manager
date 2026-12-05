pub mod checkbox;
pub mod icon;
pub mod icon_button;
pub mod menu;
pub mod popup;
pub mod selectable_text;
pub mod text_input;

use iced::{
    Font, Pixels, Size,
    advanced::{
        graphics::text::Paragraph,
        text::{self, Paragraph as _},
    },
    alignment,
};

pub fn label_width(label: &str, size: Pixels) -> f32 {
    Paragraph::with_text(text::Text {
        content: label,
        bounds: Size::INFINITE,
        size,
        line_height: text::LineHeight::default(),
        font: Font::DEFAULT,
        align_x: text::Alignment::Default,
        align_y: alignment::Vertical::Top,
        shaping: text::Shaping::Advanced,
        wrapping: text::Wrapping::None,
    })
    .min_width()
    .ceil()
}
