use iced::{
    Color, Element, Event, Font, Length, Pixels, Rectangle, Renderer, Size, Theme, Vector,
    advanced::{
        Clipboard, Layout, Shell, Widget,
        graphics::text::Paragraph,
        layout, mouse, renderer,
        renderer::Renderer as _,
        text::{self, Paragraph as _, highlighter::PlainText},
        widget::{Operation, Tree, tree},
    },
    alignment,
    widget::text_editor::{Action, Content, TextEditor},
};

pub fn centered<'a, Message: Clone + 'a>(
    content: &'a Content,
    font: Font,
    size: u32,
    color: Color,
    on_action: impl Fn(Action) -> Message + 'a,
) -> Element<'a, Message> {
    Element::new(Centered {
        editor: super::editor(content, font, size, color, on_action),
        content,
        size: Pixels(size as f32),
        font,
    })
}

// TextEditor has no horizontal alignment. Apply the same offset to the
// drawing and hit testing of each visual line, keeping its native selection.
struct Centered<'a, Message> {
    editor: TextEditor<'a, PlainText, Message>,
    content: &'a Content,
    size: Pixels,
    font: Font,
}

impl<Message: Clone> Widget<Message, Theme, Renderer> for Centered<'_, Message> {
    fn tag(&self) -> tree::Tag {
        self.editor.tag()
    }

    fn state(&self) -> tree::State {
        self.editor.state()
    }

    fn size(&self) -> Size<Length> {
        Widget::size(&self.editor)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let size = self.editor.layout(tree, renderer, limits).size();
        let paragraph = Paragraph::with_text(text::Text {
            content: &self.content.text(),
            bounds: size,
            size: self.size,
            line_height: text::LineHeight::default(),
            font: self.font,
            align_x: text::Alignment::Default,
            align_y: alignment::Vertical::Top,
            shaping: text::Shaping::Advanced,
            wrapping: text::Wrapping::WordOrGlyph,
        });
        let lines = paragraph
            .buffer()
            .layout_runs()
            .map(|run| {
                let margin = (size.width - run.line_w) / 2.0;
                let offset = if run.rtl { -margin } else { margin };
                layout::Node::new(Size::new(size.width, run.line_height))
                    .move_to((offset, run.line_top))
            })
            .collect();
        layout::Node::with_children(size, lines)
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        for line in layout.children() {
            let line = line.bounds();
            let strip = Rectangle {
                x: bounds.x,
                ..line
            };
            if let Some(clip) = viewport.intersection(&strip) {
                renderer.with_layer(clip, |renderer| {
                    renderer.with_translation(Vector::new(line.x - bounds.x, 0.0), |renderer| {
                        self.editor
                            .draw(tree, renderer, theme, style, layout, cursor, viewport);
                    });
                });
            }
        }
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        mut cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        if let Some(mut point) = cursor.position_over(bounds)
            && let Some(line) = layout
                .children()
                .map(|line| line.bounds())
                .find(|line| point.y >= line.y && point.y < line.y + line.height)
        {
            point.x = (point.x - (line.x - bounds.x))
                .clamp(bounds.x, (bounds.x + bounds.width).next_down());
            cursor = mouse::Cursor::Available(point);
        }
        self.editor.update(
            tree, event, layout, cursor, renderer, clipboard, shell, viewport,
        );
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        self.editor.operate(tree, layout, renderer, operation);
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.editor
            .mouse_interaction(tree, layout, cursor, viewport, renderer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::components::icon;
    use iced::{
        Point,
        advanced::{clipboard, renderer::Headless},
    };

    #[tokio::test]
    async fn wrapped_lines_are_centered_and_selectable_at_their_drawn_position() {
        let mut renderer = Renderer::new(Font::DEFAULT, Pixels(16.0), Some("tiny-skia"))
            .await
            .unwrap();
        iced::advanced::graphics::text::font_system()
            .write()
            .unwrap()
            .load_font(icon::FONT.into());
        let glyph = icon::glyph("menu");
        let mut content = Content::with_text(&glyph.repeat(8));
        let size = Size::new(100, 64);
        let viewport = Rectangle::with_size(Size::new(size.width as f32, size.height as f32));
        let mut view = centered(&content, icon::TYPEFACE, 16, Color::WHITE, |action| action);
        let widget = view.as_widget_mut();
        let mut tree = Tree::new(&*widget);
        let node = widget.layout(
            &mut tree,
            &renderer,
            &layout::Limits::new(Size::ZERO, viewport.size()),
        );
        let layout = Layout::new(&node);
        renderer.reset(viewport);
        widget.draw(
            &tree,
            &mut renderer,
            &Theme::Dark,
            &renderer::Style::default(),
            layout,
            mouse::Cursor::Unavailable,
            &viewport,
        );
        let pixels = renderer.screenshot(size, 1.0, Color::BLACK);
        let line_height = text::LineHeight::default().to_absolute(Pixels(16.0)).0;
        let mut messages = Vec::new();
        for line in 0..2 {
            let top = (line as f32 * line_height).ceil() as usize;
            let bottom = ((line + 1) as f32 * line_height).floor() as usize;
            let ink = pixels.chunks_exact(4).enumerate().filter_map(|(i, pixel)| {
                let y = i / size.width as usize;
                ((top..bottom).contains(&y) && pixel[0] > 64).then_some(i % size.width as usize)
            });
            let first = ink
                .clone()
                .min()
                .unwrap_or_else(|| panic!("no glyphs on line {line}, layout {node:?}"))
                as f32;
            let last = ink.max().unwrap() as f32;
            assert!((first + last + 1.0 - viewport.width).abs() <= 4.0);
            if line == 1 {
                let y = (top + bottom) as f32 / 2.0;
                let start = Point::new(first, y);
                let end = Point::new((first + last + 1.0) / 2.0, y);
                for (event, position) in [
                    (mouse::Event::ButtonPressed(mouse::Button::Left), start),
                    (mouse::Event::CursorMoved { position: end }, end),
                ] {
                    widget.update(
                        &mut tree,
                        &Event::Mouse(event),
                        layout,
                        mouse::Cursor::Available(position),
                        &renderer,
                        &mut clipboard::Null,
                        &mut Shell::new(&mut messages),
                        &viewport,
                    );
                }
            }
        }
        drop(view);
        for action in messages {
            content.perform(action);
        }
        assert_eq!(content.selection().as_deref(), Some(glyph));
    }
}
