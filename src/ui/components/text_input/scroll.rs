use std::cell::Cell;

use iced::{
    Font, Point, Rectangle, Renderer, Size,
    advanced::{
        Layout, layout,
        renderer::{self, Renderer as _},
        text::{self, Paragraph as _, Renderer as _, paragraph::Plain},
    },
    alignment,
    widget::text_input::{Value, cursor},
};

use super::{InputState, Paragraph, TEXT_SIZE};

#[derive(Default)]
pub(super) struct Scroll {
    paragraph: Plain<Paragraph>,
    value: Option<Value>,
    offset: Cell<f32>,
}

impl Scroll {
    pub fn measure(&mut self, value: &str, secure: bool, font: Font, height: f32) {
        let masked = secure.then(|| Value::new(value).secure().to_string());
        let content = masked.as_deref().unwrap_or(value);
        if self.paragraph.update(text::Text {
            content,
            bounds: Size::new(f32::INFINITY, height),
            size: TEXT_SIZE,
            line_height: text::LineHeight::default(),
            font,
            align_x: text::Alignment::Default,
            align_y: alignment::Vertical::Center,
            shaping: text::Shaping::Advanced,
            wrapping: text::Wrapping::default(),
        }) {
            self.value = Some(Value::new(content));
        }
    }

    /// Keep the native input's frame and icon fixed. Give the text enough
    /// width that Iced does not apply its own caret-relative translation.
    pub fn content_layout(&self, layout: Layout<'_>, state: &InputState) -> Option<layout::Node> {
        let bounds = layout.child(0).bounds();
        let text_width = self.paragraph.min_width();
        // Iced reserves five pixels after the caret when calculating its offset.
        let width = text_width + 5.0;
        if width <= bounds.width || self.paragraph.content().is_empty() {
            self.offset.set(0.0);
            return None;
        }
        let offset = if state.is_focused() {
            let value = self.value.as_ref()?;
            let index = match state.cursor().state(value) {
                cursor::State::Index(index) => index,
                cursor::State::Selection { end, .. } => end,
            };
            let caret = self
                .paragraph
                .raw()
                .grapheme_position(0, index)
                .unwrap_or_default()
                .x;
            let visible = (bounds.width - 1.0).max(0.0);
            self.offset
                .get()
                .clamp((caret - visible).max(0.0), caret.max(0.0))
                .min((text_width - visible).max(0.0))
        } else {
            0.0
        };
        self.offset.set(offset);

        let origin = layout.position();
        let children = layout
            .children()
            .enumerate()
            .map(|(i, child)| {
                let bounds = child.bounds();
                let position = Point::new(bounds.x - origin.x, bounds.y - origin.y);
                if i == 0 {
                    layout::Node::new(Size::new(width, bounds.height))
                        .move_to((position.x - offset, position.y))
                } else {
                    layout::Node::new(bounds.size()).move_to(position)
                }
            })
            .collect();
        Some(layout::Node::with_children(layout.bounds().size(), children).move_to(origin))
    }

    pub fn selection(&self, state: &InputState) -> Option<(usize, usize)> {
        state.cursor().selection(self.value.as_ref()?)
    }

    pub fn draw_selection(
        &self,
        renderer: &mut Renderer,
        content: Rectangle,
        clip: Rectangle,
        (start, end): (usize, usize),
        style: iced::widget::text_input::Style,
    ) {
        renderer.fill_quad(
            renderer::Quad {
                bounds: clip,
                ..Default::default()
            },
            style.background,
        );
        let paragraph = self.paragraph.raw();
        let x = |index| content.x + paragraph.grapheme_position(0, index).unwrap_or_default().x;
        let (left, right) = (x(start), x(end));
        if let Some(bounds) = clip.intersection(&Rectangle {
            x: left.min(right),
            width: (right - left).abs(),
            ..content
        }) {
            renderer.fill_quad(
                renderer::Quad {
                    bounds,
                    ..Default::default()
                },
                style.selection,
            );
        }
        renderer.fill_paragraph(
            paragraph,
            content.anchor(
                paragraph.min_bounds(),
                alignment::Horizontal::Left,
                alignment::Vertical::Center,
            ),
            style.value,
            clip,
        );
    }

    pub fn cursor_at(&self, x: f32, height: f32) -> usize {
        self.paragraph
            .raw()
            .hit_test(Point::new(x.max(0.0), height / 2.0))
            .and_then(|hit| self.paragraph.content().get(..hit.cursor()))
            .map_or(0, |prefix| Value::new(prefix).len())
    }
}
