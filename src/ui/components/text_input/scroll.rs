use std::cell::{Cell, RefCell};

use iced::{
    Animation, Font, Point, Rectangle, Renderer, Size,
    advanced::{
        Layout, layout, mouse,
        renderer::{self, Renderer as _},
        text::{self, Paragraph as _, Renderer as _, paragraph::Plain},
    },
    alignment,
    animation::Easing,
    time::Instant,
    widget::text_input::{Cursor, Value, cursor},
};

use super::{InputState, Paragraph, TEXT_SIZE};

#[derive(Default)]
pub(super) struct Scroll {
    paragraph: Plain<Paragraph>,
    value: Option<Value>,
    offset: Cell<f32>,
    wheel_animation: RefCell<Option<Animation<f32>>>,
    // Keep a wheel-selected viewport until focus, the caret, or the text changes.
    manual_at: Cell<Option<(bool, Cursor)>>,
}

impl Scroll {
    pub fn is_manual(&self) -> bool {
        self.manual_at.get().is_some()
    }

    pub fn follow_caret(&self) {
        self.manual_at.set(None);
        self.wheel_animation.take();
    }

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
            self.follow_caret();
        }
    }

    fn max_offset(&self, visible_width: f32) -> f32 {
        (self.paragraph.min_width() - (visible_width - 1.0).max(0.0)).max(0.0)
    }

    pub fn wheel(
        &mut self,
        delta: mouse::ScrollDelta,
        visible_width: f32,
        state: &InputState,
    ) -> bool {
        let (x, y, unit) = match delta {
            mouse::ScrollDelta::Lines { x, y } => (x, y, 60.0),
            mouse::ScrollDelta::Pixels { x, y } => (x, y, 1.0),
        };
        // Some backends already report shifted wheel movement on the horizontal axis.
        let distance = if y == 0.0 { x } else { y } * unit;
        if self.paragraph.min_width() <= visible_width || distance == 0.0 {
            return false;
        }
        let limit = self.max_offset(visible_width);
        let animation = self.wheel_animation.get_mut();
        match delta {
            mouse::ScrollDelta::Lines { .. } => {
                let motion = animation.get_or_insert_with(|| {
                    Animation::new(self.offset.get())
                        .very_quick()
                        .easing(Easing::EaseOutQuad)
                });
                let target = (motion.value().min(limit) - distance).clamp(0.0, limit);
                motion.go_mut(target, Instant::now());
            }
            mouse::ScrollDelta::Pixels { .. } => {
                *animation = None;
                self.offset
                    .set((self.offset.get() - distance).clamp(0.0, limit));
            }
        }
        self.manual_at
            .set(Some((state.is_focused(), state.cursor())));
        true
    }

    pub fn advance(&mut self, now: Instant) -> bool {
        let animation = self.wheel_animation.get_mut();
        let Some(motion) = animation else {
            return false;
        };
        if motion.is_animating(now) {
            self.offset.set(motion.interpolate_with(|x| x, now));
            true
        } else {
            self.offset.set(motion.value());
            *animation = None;
            false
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
            self.follow_caret();
            return None;
        }
        let manual = self.manual_at.get() == Some((state.is_focused(), state.cursor()));
        if !manual && self.is_manual() {
            self.follow_caret();
        }
        let offset = if manual {
            self.offset.get().min(self.max_offset(bounds.width))
        } else if state.is_focused() {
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
                .min(self.max_offset(bounds.width))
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
