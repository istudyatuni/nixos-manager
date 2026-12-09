use std::cell::RefCell;

use iced::{
    Element, Event, Font, Length, Padding, Pixels, Rectangle, Renderer, Size, Theme,
    advanced::{
        Clipboard, Layout, Shell, Widget, clipboard, input_method, layout, mouse, renderer,
        renderer::Renderer as _,
        text::Renderer as TextRenderer,
        widget::{Operation, Tree, tree},
    },
    keyboard,
    widget::{TextInput as IcedTextInput, text_input as native},
};

use crate::ui::style::inputs;

mod history;
mod scroll;
#[cfg(test)]
mod tests;

use history::{Action as HistoryAction, History};

const TEXT_SIZE: Pixels = Pixels(15.0);
type Paragraph = <Renderer as TextRenderer>::Paragraph;
type InputState = native::State<Paragraph>;

struct State {
    history: History,
    scroll: scroll::Scroll,
    window_focused: bool,
    modifiers: keyboard::Modifiers,
}

pub struct TextInput<'a, Message> {
    inner: IcedTextInput<'a, InputMessage>,
    value: String,
    on_input: Option<Box<dyn Fn(String) -> Message + 'a>>,
    on_submit: Option<Box<dyn Fn(keyboard::Modifiers) -> Message + 'a>>,
    font: Option<Font>,
    secure: bool,
    digits_only: bool,
}

#[derive(Clone)]
enum InputMessage {
    Changed(String),
    Submit,
}

pub fn text_input<'a, Message: Clone>(placeholder: &str, value: &str) -> TextInput<'a, Message> {
    TextInput {
        inner: IcedTextInput::new(placeholder, value)
            .size(TEXT_SIZE)
            .padding([8, 10])
            .style(inputs::input),
        value: value.to_owned(),
        on_input: None,
        on_submit: None,
        font: None,
        secure: false,
        digits_only: false,
    }
}

pub fn input_state(tree: &mut Tree) -> &mut InputState {
    tree.children[0].state.downcast_mut()
}

pub fn record_edit(tree: &mut Tree, value: &str) {
    let cursor = input_state(tree).cursor();
    tree.state
        .downcast_mut::<State>()
        .history
        .record(value, cursor);
}

impl<'a, Message: Clone> TextInput<'a, Message> {
    pub fn on_input_maybe(mut self, on_input: Option<impl Fn(String) -> Message + 'a>) -> Self {
        self.inner = self
            .inner
            .on_input_maybe(on_input.as_ref().map(|_| InputMessage::Changed));
        self.on_input = on_input.map(|callback| Box::new(callback) as _);
        self
    }

    pub fn on_submit_maybe(self, message: Option<Message>) -> Self
    where
        Message: 'a,
    {
        self.on_submit_with_modifiers_maybe(message.map(|message| move |_| message.clone()))
    }

    pub fn on_submit_with_modifiers_maybe(
        mut self,
        on_submit: Option<impl Fn(keyboard::Modifiers) -> Message + 'a>,
    ) -> Self {
        self.inner = self
            .inner
            .on_submit_maybe(on_submit.as_ref().map(|_| InputMessage::Submit));
        self.on_submit = on_submit.map(|callback| Box::new(callback) as _);
        self
    }

    pub fn secure(mut self, secure: bool) -> Self {
        self.secure = secure;
        self.inner = self.inner.secure(secure);
        self
    }

    pub fn invalid(mut self, invalid: bool) -> Self {
        if invalid {
            self.inner = self.inner.style(inputs::invalid_input);
        }
        self
    }

    pub fn digits_only(mut self) -> Self {
        self.digits_only = true;
        self
    }

    pub fn id(mut self, id: impl Into<iced::widget::Id>) -> Self {
        self.inner = self.inner.id(id);
        self
    }

    pub fn font(mut self, font: Font) -> Self {
        self.font = Some(font);
        self.inner = self.inner.font(font);
        self
    }

    pub fn width(mut self, width: impl Into<Length>) -> Self {
        self.inner = self.inner.width(width);
        self
    }

    pub fn padding(mut self, padding: impl Into<Padding>) -> Self {
        self.inner = self.inner.padding(padding);
        self
    }

    pub fn icon(mut self, icon: native::Icon<Font>) -> Self {
        self.inner = self.inner.icon(icon);
        self
    }
}

impl<Message: Clone> Widget<Message, Theme, Renderer> for TextInput<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State {
            history: History::new(self.value.clone()),
            scroll: scroll::Scroll::default(),
            window_focused: true,
            modifiers: keyboard::Modifiers::NONE,
        })
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.inner as &dyn Widget<_, _, _>)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.children[0].diff(&self.inner as &dyn Widget<_, _, _>);
        let state = tree.state.downcast_mut::<State>();
        if state.history.value != self.value {
            // A form reset or automatic value change starts a new editing history.
            state.history = History::new(self.value.clone());
            state.scroll.follow_caret();
        }
    }

    fn size(&self) -> Size<Length> {
        Widget::size(&self.inner)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let node = Widget::layout(&mut self.inner, &mut tree.children[0], renderer, limits);
        let state = tree.state.downcast_mut::<State>();
        state.scroll.measure(
            &state.history.value,
            self.secure,
            self.font.unwrap_or_else(|| renderer.default_font()),
            node.children()[0].size().height,
        );
        node
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        self.inner
            .operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_mut::<State>();
        match event {
            Event::Window(iced::window::Event::RedrawRequested(now)) => {
                if state.scroll.advance(*now) {
                    shell.request_redraw();
                }
            }
            Event::Window(iced::window::Event::Focused) => state.window_focused = true,
            Event::Window(iced::window::Event::Unfocused) => {
                state.window_focused = false;
                state.modifiers = keyboard::Modifiers::NONE;
            }
            Event::Keyboard(
                keyboard::Event::ModifiersChanged(modifiers)
                | keyboard::Event::KeyPressed { modifiers, .. }
                | keyboard::Event::KeyReleased { modifiers, .. },
            ) => state.modifiers = *modifiers,
            _ => {}
        }
        let State {
            history,
            scroll,
            modifiers,
            ..
        } = state;
        let inner = &mut tree.children[0];
        let state = inner.state.downcast_mut::<InputState>();
        use keyboard::key::Named::{ArrowLeft, ArrowRight, End, Home};
        if state.is_focused()
            && scroll.is_manual()
            && matches!(
                event,
                Event::Keyboard(keyboard::Event::KeyPressed {
                    key: keyboard::Key::Named(ArrowLeft | ArrowRight | Home | End),
                    ..
                })
            )
        {
            scroll.follow_caret();
            shell.request_redraw();
        }
        let visible_text = layout.child(0).bounds();
        let content = scroll.content_layout(layout, state);
        if let Event::Mouse(mouse::Event::WheelScrolled { delta }) = event
            && modifiers.shift()
            && cursor.is_over(layout.bounds())
            && cursor.is_over(*viewport)
            && scroll.wheel(*delta, visible_text.width, state)
        {
            shell.capture_event();
            shell.request_redraw();
            return;
        }
        let layout = content.as_ref().map(Layout::new).unwrap_or(layout);
        let mut commit = None;
        let mut restored_cursor = None;

        if self.on_input.is_some()
            && state.is_focused()
            && let Some(action) = HistoryAction::from_event(event)
        {
            shell.capture_event();
            let Some(cursor) = history.restore(action, state.cursor()) else {
                return;
            };
            restored_cursor = Some(cursor.state(&native::Value::new(&history.value)));
            state.select_all();
            commit = Some(history.value.clone());
        } else if matches!(
            event,
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Middle))
        ) {
            if self.on_input.is_some()
                && cursor.is_over(*viewport)
                && let Some(position) = cursor.position_over(layout.bounds())
            {
                let bounds = layout
                    .children()
                    .next()
                    .expect("text input layout")
                    .bounds();
                let index = scroll.cursor_at(position.x - bounds.x, bounds.height);
                state.focus();
                state.move_cursor_to(index);
                shell.capture_event();
                shell.request_redraw();

                let content: String = clipboard
                    .read(clipboard::Kind::Primary)
                    .unwrap_or_default()
                    .chars()
                    .filter(|character| !character.is_control())
                    .collect();
                if content.is_empty() {
                    return;
                }
                commit = Some(content);
            } else if state.is_focused() {
                state.unfocus();
                shell.request_redraw();
            }
        }

        if self.digits_only {
            if commit.is_none() && self.on_input.is_some() && state.is_focused() {
                commit = match event {
                    Event::Keyboard(keyboard::Event::KeyPressed {
                        key,
                        physical_key,
                        modifiers,
                        ..
                    }) if modifiers.command()
                        && !modifiers.alt()
                        && key.to_latin(*physical_key) == Some('v') =>
                    {
                        Some(
                            clipboard
                                .read(clipboard::Kind::Standard)
                                .unwrap_or_default(),
                        )
                    }
                    Event::InputMethod(input_method::Event::Commit(value)) => Some(value.clone()),
                    _ => None,
                };
            }
            if let Some(value) = &mut commit {
                value.retain(|character| character.is_ascii_digit());
                if value.is_empty() && restored_cursor.is_none() {
                    shell.capture_event();
                    return;
                }
            }
        }

        // Use Iced's editing path for restoring snapshots and inserting pasted text.
        let commit = commit.map(|value| Event::InputMethod(input_method::Event::Commit(value)));
        let filtered_key = self
            .digits_only
            .then(|| without_non_digit_key_text(event))
            .flatten();
        let cursor_before = state.cursor();
        let mut messages = Vec::new();
        let mut input_shell = Shell::new(&mut messages);
        // A field opened by Ctrl+F missed the initial ModifiersChanged event.
        // Iced's text input uses its cached modifiers to dispatch shortcuts.
        if state.is_focused()
            && let Event::Keyboard(keyboard::Event::KeyPressed { modifiers, .. }) = event
        {
            self.inner.update(
                inner,
                &Event::Keyboard(keyboard::Event::ModifiersChanged(*modifiers)),
                layout,
                cursor,
                renderer,
                clipboard,
                &mut input_shell,
                viewport,
            );
        }
        self.inner.update(
            inner,
            commit.as_ref().or(filtered_key.as_ref()).unwrap_or(event),
            layout,
            cursor,
            renderer,
            clipboard,
            &mut input_shell,
            viewport,
        );
        if content.is_some()
            && let input_method::InputMethod::Enabled { cursor, .. } =
                input_shell.input_method_mut()
        {
            // The start of a selection can be outside the visible text.
            cursor.x = cursor.x.clamp(
                visible_text.x,
                visible_text.x + (visible_text.width - cursor.width).max(0.0),
            );
        }
        if let Some(cursor) = restored_cursor {
            let state = inner.state.downcast_mut::<InputState>();
            match cursor {
                native::cursor::State::Index(index) => state.move_cursor_to(index),
                native::cursor::State::Selection { start, end } => state.select_range(start, end),
            }
            shell.request_redraw();
        } else if !self.secure && commit.is_none() && input_shell.is_event_captured() {
            let cursor = inner.state.downcast_ref::<InputState>().cursor();
            let select_all = matches!(
                event,
                Event::Keyboard(keyboard::Event::KeyPressed {
                    key, physical_key, modifiers, ..
                }) if modifiers.control() && key.to_latin(*physical_key) == Some('a')
            );
            if cursor != cursor_before || select_all {
                let value = native::Value::new(&history.value);
                if let Some((start, end)) = cursor.selection(&value) {
                    clipboard.write(
                        clipboard::Kind::Primary,
                        value.select(start, end).to_string(),
                    );
                }
            }
        }
        let state = RefCell::new(tree.state.downcast_mut::<State>());
        shell.merge(input_shell, |message| match message {
            InputMessage::Changed(value) => {
                let mut state = state.borrow_mut();
                state.history.record(&value, cursor_before);
                state.scroll.follow_caret();
                state.scroll.measure(
                    &value,
                    self.secure,
                    self.font.unwrap_or_else(|| renderer.default_font()),
                    layout.child(0).bounds().height,
                );
                self.on_input.as_ref().expect("editable text input")(value)
            }
            InputMessage::Submit => {
                let modifiers = match event {
                    Event::Keyboard(keyboard::Event::KeyPressed { modifiers, .. }) => *modifiers,
                    _ => keyboard::Modifiers::NONE,
                };
                self.on_submit.as_ref().expect("text input submit callback")(modifiers)
            }
        });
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
        let inner = &tree.children[0];
        let draw = |renderer: &mut Renderer, layout| {
            Widget::draw(
                &self.inner,
                inner,
                renderer,
                theme,
                style,
                layout,
                cursor,
                viewport,
            );
        };
        draw(renderer, layout);
        let state = tree.state.downcast_ref::<State>();
        let input = inner.state.downcast_ref::<InputState>();
        let bounds = layout.child(0).bounds();
        if state.window_focused
            && (input.is_focused() || state.scroll.is_manual())
            && let Some(content) = state.scroll.content_layout(layout, input)
            && let Some(clip) = viewport.intersection(&bounds)
        {
            // Repaint the text area at the stored offset, leaving the frame and icon in place.
            renderer.with_layer(clip, |renderer| {
                let content = Layout::new(&content);
                if input.is_focused()
                    && let Some(selection) = state.scroll.selection(input)
                {
                    // Iced clips native selections to the (wider) content node.
                    // Constrain the selection and text to the actual viewport.
                    let status = if self.on_input.is_some() {
                        native::Status::Focused {
                            is_hovered: cursor.is_over(layout.bounds()),
                        }
                    } else {
                        native::Status::Disabled
                    };
                    state.scroll.draw_selection(
                        renderer,
                        content.child(0).bounds(),
                        clip,
                        selection,
                        inputs::input(theme, status),
                    );
                } else {
                    draw(renderer, content);
                }
            });
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.inner
            .mouse_interaction(&tree.children[0], layout, cursor, viewport, renderer)
    }
}

fn without_non_digit_key_text(event: &Event) -> Option<Event> {
    let Event::Keyboard(keyboard::Event::KeyPressed {
        text: Some(text), ..
    }) = event
    else {
        return None;
    };
    if text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    // Drop the text but let Iced handle the key itself, including shortcuts.
    let mut event = event.clone();
    if let Event::Keyboard(keyboard::Event::KeyPressed { text, .. }) = &mut event {
        *text = None;
    }
    Some(event)
}

impl<'a, Message: Clone + 'a> From<TextInput<'a, Message>> for Element<'a, Message> {
    fn from(input: TextInput<'a, Message>) -> Self {
        Element::new(input)
    }
}
