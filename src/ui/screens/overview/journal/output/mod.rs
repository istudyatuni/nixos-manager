use std::{cell::RefCell, num::NonZeroUsize};

use iced::{
    Element, Event, Fill, Length, Rectangle, Renderer, Shrink, Size, Theme,
    advanced::{
        Clipboard, Layout, Shell, Widget, clipboard, layout, mouse, renderer,
        widget::{Operation, Tree, operation::Focusable, tree},
    },
    keyboard::{self, Key, key::Named},
};

use super::{Message, SearchAction};
use crate::{command_runner::LogLine, config::DEFAULT_LOG_LINE_LIMIT, ui::style::spacing};

mod log;
mod scroll;
mod search;

use log::{Log, Select};

pub struct Output {
    log: RefCell<Log>,
    scroll: scroll::Position,
    line_limit: NonZeroUsize,
}

impl Default for Output {
    fn default() -> Self {
        Self {
            log: RefCell::default(),
            scroll: scroll::Position::default(),
            line_limit: DEFAULT_LOG_LINE_LIMIT,
        }
    }
}

impl Output {
    pub fn from_archive(lines: Vec<LogLine>) -> Self {
        let mut output = Self {
            line_limit: NonZeroUsize::MAX,
            ..Self::default()
        };
        output.append(lines);
        output
    }

    pub fn is_search_open(&self) -> bool {
        self.log.borrow().search.is_some()
    }

    pub fn search_info(&self) -> Option<(String, usize, usize)> {
        let log = self.log.borrow();
        let search = log.search.as_ref()?;
        let (current, total) = search.count();
        Some((search.query.clone(), current, total))
    }

    pub fn update_search(&mut self, action: SearchAction) {
        let log = self.log.get_mut();
        match action {
            SearchAction::Open => {
                log.search.get_or_insert_with(Default::default);
            }
            SearchAction::Close => log.search = None,
            SearchAction::Query(query) => log.set_query(query),
            SearchAction::Next | SearchAction::Previous => {
                if let Some(search) = &mut log.search {
                    search.advance(matches!(action, SearchAction::Next));
                }
            }
        }
    }

    pub fn is_empty(&self) -> bool {
        self.log.borrow().is_empty()
    }

    pub fn text(&self) -> Option<String> {
        self.log.borrow().text()
    }

    pub fn append(&mut self, lines: impl IntoIterator<Item = LogLine>) {
        self.log.get_mut().append(lines, self.line_limit);
    }

    pub fn set_line_limit(&mut self, limit: NonZeroUsize) {
        self.line_limit = limit;
        self.log.get_mut().retain_last(limit);
    }

    pub fn clear(&mut self) {
        *self = Self {
            line_limit: self.line_limit,
            ..Self::default()
        };
    }

    pub fn view(&self) -> Element<'_, Message> {
        self.scroll
            .view(Element::new(View { output: self }), &self.log)
    }
}

#[derive(Default)]
struct Interaction {
    focused: bool,
    pressed: bool,
    last_click: Option<mouse::Click>,
}

impl Focusable for Interaction {
    fn is_focused(&self) -> bool {
        self.focused
    }

    fn focus(&mut self) {
        self.focused = true;
    }

    fn unfocus(&mut self) {
        *self = Self::default();
    }
}

struct View<'a> {
    output: &'a Output,
}

impl Widget<Message, Theme, Renderer> for View<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Interaction>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Interaction::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Fill, Shrink)
    }

    fn layout(
        &mut self,
        _tree: &mut Tree,
        _renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let width = limits.max().width;
        let padding = spacing::MD * 2.0;
        let height = self
            .output
            .log
            .borrow_mut()
            .layout((width - padding).max(0.0));
        layout::Node::new(Size::new(width, height + padding))
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        _renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        operation.focusable(
            None,
            layout.bounds(),
            tree.state.downcast_mut::<Interaction>(),
        );
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        _theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.output.log.borrow_mut().draw(
            renderer,
            layout.bounds().shrink(spacing::MD),
            *viewport,
            tree.state.downcast_ref::<Interaction>().focused,
        );
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_mut::<Interaction>();
        let bounds = layout.bounds().shrink(spacing::MD);
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let Some(point) = cursor
                    .position_over(bounds)
                    .filter(|&point| viewport.contains(point))
                else {
                    if state.focused {
                        *state = Interaction::default();
                        shell.request_redraw();
                    }
                    return;
                };
                let click = mouse::Click::new(point, mouse::Button::Left, state.last_click);
                let select = if click.kind() == mouse::click::Kind::Double {
                    Select::Word
                } else {
                    Select::Start
                };
                state.focused = true;
                state.pressed = true;
                state.last_click = Some(click);
                self.output
                    .log
                    .borrow_mut()
                    .select_at(bounds, *viewport, point, select);
            }
            Event::Mouse(mouse::Event::CursorMoved { .. })
                if state.pressed
                    && state
                        .last_click
                        .is_some_and(|click| click.kind() != mouse::click::Kind::Double) =>
            {
                let Some(point) = cursor.land().position() else {
                    return;
                };
                self.output
                    .log
                    .borrow_mut()
                    .select_at(bounds, *viewport, point, Select::Extend);
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                if std::mem::take(&mut state.pressed) {
                    copy_primary(&self.output.log.borrow(), clipboard);
                }
                return;
            }
            Event::Keyboard(keyboard::Event::KeyPressed {
                key,
                physical_key,
                modifiers,
                ..
            }) if state.focused => {
                let mut log = self.output.log.borrow_mut();
                match key.to_latin(*physical_key) {
                    Some('c') if modifiers.command() => {
                        if let Some(text) = log.copy_selection() {
                            clipboard.write(clipboard::Kind::Standard, text);
                        }
                        shell.capture_event();
                        return;
                    }
                    Some('a') if modifiers.command() => {
                        log.select_all();
                        copy_primary(&log, clipboard);
                    }
                    _ if key.as_ref() == Key::Named(Named::Escape) => {
                        *state = Interaction::default();
                    }
                    _ => return,
                }
            }
            _ => return,
        }
        shell.capture_event();
        shell.request_redraw();
    }

    fn mouse_interaction(
        &self,
        _tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        _renderer: &Renderer,
    ) -> mouse::Interaction {
        if cursor.is_over(layout.bounds().shrink(spacing::MD)) && cursor.is_over(*viewport) {
            mouse::Interaction::Text
        } else {
            mouse::Interaction::None
        }
    }
}

fn copy_primary(log: &Log, clipboard: &mut dyn Clipboard) {
    if let Some(text) = log.copy_selection() {
        clipboard.write(clipboard::Kind::Primary, text);
    }
}

#[cfg(test)]
mod tests {
    use iced::{
        Font, Pixels, Point,
        advanced::renderer::{Headless, Renderer as _},
    };

    use super::*;

    #[derive(Default)]
    struct PrimaryClipboard(Option<String>);

    impl Clipboard for PrimaryClipboard {
        fn read(&self, _kind: clipboard::Kind) -> Option<String> {
            None
        }

        fn write(&mut self, kind: clipboard::Kind, contents: String) {
            assert_eq!(kind, clipboard::Kind::Primary);
            self.0 = Some(contents);
        }
    }

    #[tokio::test]
    async fn scrolled_text_stays_still_as_lines_arrive_and_old_lines_expire() {
        use crate::{config::UI_SCALES, ui::icon};
        use iced::advanced::graphics::text::font_system;

        let mut renderer =
            <Renderer as Headless>::new(Font::DEFAULT, Pixels(16.0), Some("tiny-skia"))
                .await
                .expect("software renderer");
        // use bundled glyphs so the test also renders text without system fonts
        font_system().write().unwrap().load_font(icon::FONT.into());
        let short = icon::glyph("check");
        let wrapped = short.repeat(16);
        let line = |i| LogLine {
            text: format!("{} {i}", if i % 4 == 0 { &wrapped } else { short }),
            is_command: false,
            failure: None,
        };
        let mut output = Output::default();
        output.set_line_limit(NonZeroUsize::new(100).unwrap());
        output.append((0..96).map(line));
        let viewport = Rectangle::with_size(Size::new(160.0, 100.0));
        let limits = layout::Limits::new(Size::ZERO, viewport.size());
        let mut tree = Tree::new(&output.view());
        let mut snapshot = |output: &Output, scroll_up: bool| {
            let mut view = output.view();
            let widget = view.as_widget_mut();
            tree.diff(&*widget);
            let node = widget.layout(&mut tree, &renderer, &limits);
            let layout = Layout::new(&node);
            let cursor = mouse::Cursor::Available(viewport.center());
            if scroll_up {
                widget.update(
                    &mut tree,
                    &Event::Mouse(mouse::Event::WheelScrolled {
                        delta: mouse::ScrollDelta::Pixels { x: 0.0, y: 500.0 },
                    }),
                    layout,
                    cursor,
                    &renderer,
                    &mut clipboard::Null,
                    &mut Shell::new(&mut Vec::new()),
                    &viewport,
                );
            }
            renderer.reset(viewport);
            widget.draw(
                &tree,
                &mut renderer,
                &Theme::Dark,
                &renderer::Style::default(),
                layout,
                cursor,
                &viewport,
            );
            // leave the moving scrollbar outside the screenshot
            UI_SCALES.map(|percent| {
                let scale = f32::from(percent) / 100.0;
                let size = Size::new((120.0 * scale) as u32, (100.0 * scale) as u32);
                renderer.screenshot(size, scale, iced::Color::BLACK)
            })
        };
        let initial = snapshot(&output, true);
        assert!(initial[0].chunks_exact(4).any(|pixel| pixel[0] > 100));
        for i in 96..116 {
            output.append([line(i)]);
            for (n, current) in snapshot(&output, false).iter().enumerate() {
                assert!(
                    current == &initial[n],
                    "text moved on line {i} at {}%",
                    UI_SCALES[n]
                );
            }
        }
    }

    #[tokio::test]
    async fn double_click_selects_the_log_word_and_copies_it_to_primary() {
        let renderer = <Renderer as Headless>::new(Font::DEFAULT, Pixels(16.0), Some("tiny-skia"))
            .await
            .expect("software renderer");
        let output = Output::from_archive(vec![LogLine {
            text: "$ проверка: detail".into(),
            is_command: true,
            failure: None,
        }]);
        let mut view = output.view();
        let widget = view.as_widget_mut();
        let mut tree = Tree::new(&*widget);
        let size = Size::new(400.0, 100.0);
        let node = widget.layout(&mut tree, &renderer, &layout::Limits::new(Size::ZERO, size));
        let point = Point::new(spacing::MD + 32.0, spacing::MD + 4.0);
        let moved = Point::new(point.x + 1.0, point.y);
        let mut clipboard = PrimaryClipboard::default();
        let press = mouse::Event::ButtonPressed(mouse::Button::Left);
        let release = mouse::Event::ButtonReleased(mouse::Button::Left);
        for (event, position) in [
            (press, point),
            (release, point),
            (press, point),
            (mouse::Event::CursorMoved { position: moved }, moved),
            (release, moved),
        ] {
            widget.update(
                &mut tree,
                &Event::Mouse(event),
                Layout::new(&node),
                mouse::Cursor::Available(position),
                &renderer,
                &mut clipboard,
                &mut Shell::new(&mut Vec::new()),
                &Rectangle::with_size(size),
            );
        }
        assert_eq!(clipboard.0.as_deref(), Some("проверка"));
    }

    #[tokio::test]
    async fn releasing_a_multiline_log_selection_copies_it_to_primary() {
        let renderer = <Renderer as Headless>::new(Font::DEFAULT, Pixels(16.0), Some("tiny-skia"))
            .await
            .expect("software renderer");
        let mut output = Output::default();
        output.append(["first line", "second line"].map(|line| LogLine {
            text: line.to_owned(),
            is_command: false,
            failure: None,
        }));

        let mut view = output.view();
        let widget = view.as_widget_mut();
        let mut tree = Tree::new(&*widget);
        let size = Size::new(400.0, 100.0);
        let node = widget.layout(&mut tree, &renderer, &layout::Limits::new(Size::ZERO, size));
        let start = Point::new(spacing::MD + 1.0, spacing::MD + 1.0);
        let end = Point::new(200.0, node.size().height - spacing::MD - 1.0);
        let mut clipboard = PrimaryClipboard::default();
        for (event, position) in [
            (mouse::Event::ButtonPressed(mouse::Button::Left), start),
            (mouse::Event::CursorMoved { position: end }, end),
            (mouse::Event::ButtonReleased(mouse::Button::Left), end),
        ] {
            widget.update(
                &mut tree,
                &Event::Mouse(event),
                Layout::new(&node),
                mouse::Cursor::Available(position),
                &renderer,
                &mut clipboard,
                &mut Shell::new(&mut Vec::new()),
                &Rectangle::with_size(size),
            );
        }
        assert_eq!(clipboard.0.as_deref(), Some("first line\nsecond line"));
    }
}
