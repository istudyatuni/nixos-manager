use iced::{
    Element, Event, Font, Pixels, Rectangle, Renderer, Size,
    advanced::{
        Layout, Shell, clipboard, input_method, layout, mouse, renderer::Headless, widget::Tree,
    },
    event,
    keyboard::{self, Modifiers, key},
};

use super::{input_state, text_input};

#[tokio::test]
async fn digit_input_filters_keyboard_clipboard_and_input_method_text() {
    struct Clipboard(&'static str);

    impl clipboard::Clipboard for Clipboard {
        fn read(&self, _: clipboard::Kind) -> Option<String> {
            Some(self.0.into())
        }

        fn write(&mut self, _: clipboard::Kind, _: String) {}
    }

    let renderer = <Renderer as Headless>::new(Font::DEFAULT, Pixels(16.0), Some("tiny-skia"))
        .await
        .expect("software renderer");
    let viewport = Rectangle::with_size(Size::new(240.0, 40.0));
    let press = |key: keyboard::Key, physical_key, modifiers, text| {
        Event::Keyboard(keyboard::Event::KeyPressed {
            key: key.clone(),
            modified_key: key,
            physical_key: key::Physical::Code(physical_key),
            location: keyboard::Location::Standard,
            modifiers,
            repeat: false,
            text,
        })
    };
    let paste = press(
        keyboard::Key::Character("v".into()),
        key::Code::KeyV,
        Modifiers::COMMAND,
        None,
    );
    let middle_click = Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Middle));
    for (event, initial, clipboard, result) in [
        (
            press(
                keyboard::Key::Character("a".into()),
                key::Code::KeyA,
                Modifiers::NONE,
                Some("a".into()),
            ),
            "100",
            "",
            None,
        ),
        (
            press(
                keyboard::Key::Character("7".into()),
                key::Code::Digit7,
                Modifiers::NONE,
                Some("7".into()),
            ),
            "100",
            "",
            Some("7"),
        ),
        (
            press(
                keyboard::Key::Named(key::Named::Backspace),
                key::Code::Backspace,
                Modifiers::NONE,
                None,
            ),
            "100",
            "",
            Some(""),
        ),
        (paste.clone(), "100", "abc", None),
        (paste, "100", "+1 200", Some("1200")),
        (middle_click, "", "1a2", Some("12")),
        (
            Event::InputMethod(input_method::Event::Commit("1é50０".into())),
            "100",
            "",
            Some("150"),
        ),
    ] {
        let mut view: Element<'_, String> = text_input("", initial)
            .digits_only()
            .on_input_maybe(Some(|text| text))
            .into();
        let widget = view.as_widget_mut();
        let mut tree = Tree::new(&*widget);
        input_state(&mut tree).focus();
        input_state(&mut tree).select_all();
        let before = input_state(&mut tree).cursor();
        let node = widget.layout(
            &mut tree,
            &renderer,
            &layout::Limits::new(Size::ZERO, viewport.size()),
        );
        let mut messages = Vec::new();
        widget.update(
            &mut tree,
            &event,
            Layout::new(&node),
            mouse::Cursor::Available(node.bounds().center()),
            &renderer,
            &mut Clipboard(clipboard),
            &mut Shell::new(&mut messages),
            &viewport,
        );
        assert_eq!(
            messages.iter().map(String::as_str).collect::<Vec<_>>(),
            result.into_iter().collect::<Vec<_>>()
        );
        if result.is_none() {
            assert_eq!(input_state(&mut tree).cursor(), before);
        }
    }
}

#[tokio::test]
async fn shift_wheel_scrolls_overflow_under_the_pointer_without_moving_the_caret() {
    use iced::advanced::text::Renderer as _;
    use iced::time::{Duration, Instant};
    use mouse::ScrollDelta::{Lines, Pixels};

    let renderer =
        <Renderer as Headless>::new(Font::DEFAULT, iced::Pixels(16.0), Some("tiny-skia"))
            .await
            .expect("software renderer");
    let viewport = Rectangle::with_size(Size::new(160.0, 60.0));
    for (length, focused) in [(1, false), (100, false), (100, true)] {
        let value = Renderer::CHECKMARK_ICON.to_string().repeat(length);
        let mut view: Element<'_, String> = text_input("", &value)
            .font(Renderer::ICON_FONT)
            .on_input_maybe(Some(|text| text))
            .into();
        let widget = view.as_widget_mut();
        let mut tree = Tree::new(&*widget);
        if focused {
            input_state(&mut tree).focus();
            input_state(&mut tree).select_range(2, 0);
        }
        let caret = input_state(&mut tree).cursor();
        let node = widget.layout(
            &mut tree,
            &renderer,
            &layout::Limits::new(Size::ZERO, viewport.size()),
        );
        let layout = Layout::new(&node);
        let inside = mouse::Cursor::Available(layout.bounds().center());
        let outside = mouse::Cursor::Available(iced::Point::new(10.0, viewport.height - 1.0));
        let mut send = |event, pointer| {
            let mut messages = Vec::new();
            let mut shell = Shell::new(&mut messages);
            widget.update(
                &mut tree,
                &event,
                layout,
                pointer,
                &renderer,
                &mut clipboard::Null,
                &mut shell,
                &viewport,
            );
            let status = shell.event_status();
            assert!(messages.is_empty());
            let input = tree.children[0].state.downcast_ref::<super::InputState>();
            assert_eq!(input.cursor(), caret);
            assert_eq!(input.is_focused(), focused);
            let scroll = &tree.state.downcast_ref::<super::State>().scroll;
            let offset = scroll.content_layout(layout, input).map_or(0.0, |content| {
                layout.child(0).bounds().x - Layout::new(&content).child(0).bounds().x
            });
            (status, offset)
        };
        let wheel = |delta| Event::Mouse(mouse::Event::WheelScrolled { delta });
        let down = wheel(Lines { x: 0.0, y: -1.0 });
        let shift = |modifiers| Event::Keyboard(keyboard::Event::ModifiersChanged(modifiers));
        use event::Status::{Captured, Ignored};
        assert_eq!(send(down.clone(), inside), (Ignored, 0.0));
        send(shift(Modifiers::SHIFT), inside);
        assert_eq!(send(down.clone(), outside), (Ignored, 0.0));
        if length == 1 {
            assert_eq!(send(down, inside), (Ignored, 0.0));
            continue;
        }
        let frame = |at| Event::Window(iced::window::Event::RedrawRequested(at));
        let mut at = Instant::now();
        assert_eq!(send(down.clone(), inside), (Captured, 0.0));
        assert_eq!(send(down.clone(), inside), (Captured, 0.0));
        // Step through frame timestamps without waiting for a real display.
        let last = Instant::now() + Duration::from_secs(1);
        let mut intermediate = false;
        while at < last {
            let (_, offset) = send(frame(at), inside);
            if offset == 120.0 {
                break;
            }
            intermediate |= offset > 0.0;
            at += Duration::from_millis(16);
        }
        assert!(intermediate && at < last);
        assert_eq!(
            send(wheel(Pixels { x: 15.0, y: 0.0 }), inside),
            (Captured, 105.0)
        );
        assert_eq!(
            send(wheel(Lines { x: 0.0, y: 2.0 }), inside),
            (Captured, 105.0)
        );
        assert_eq!(send(frame(last), inside).1, 0.0);
        let (status, limit) = send(wheel(Pixels { x: 0.0, y: -1e6 }), inside);
        assert_eq!(status, Captured);
        assert!((60.0..1e6).contains(&limit));
        assert_eq!(send(down.clone(), inside), (Captured, limit));
        send(shift(Modifiers::NONE), inside);
        assert_eq!(send(down, inside), (Ignored, limit));
    }
}

#[tokio::test]
async fn a_newly_focused_input_pastes_while_control_is_already_held() {
    struct Clipboard;
    impl clipboard::Clipboard for Clipboard {
        fn read(&self, kind: clipboard::Kind) -> Option<String> {
            assert_eq!(kind, clipboard::Kind::Standard);
            Some("search term".into())
        }

        fn write(&mut self, _: clipboard::Kind, _: String) {}
    }

    let renderer = <Renderer as Headless>::new(Font::DEFAULT, Pixels(16.0), Some("tiny-skia"))
        .await
        .expect("software renderer");
    let viewport = Rectangle::with_size(Size::new(240.0, 40.0));
    // Ctrl was pressed before Ctrl+F created and focused this input.
    for character in ["v", "м"] {
        let mut view: Element<'_, String> =
            text_input("", "").on_input_maybe(Some(|text| text)).into();
        let widget = view.as_widget_mut();
        let mut tree = Tree::new(&*widget);
        let node = widget.layout(
            &mut tree,
            &renderer,
            &layout::Limits::new(Size::ZERO, viewport.size()),
        );
        input_state(&mut tree).focus();
        let key = keyboard::Key::Character(character.into());
        let mut messages = Vec::new();
        widget.update(
            &mut tree,
            &Event::Keyboard(keyboard::Event::KeyPressed {
                key: key.clone(),
                modified_key: key,
                physical_key: key::Physical::Code(key::Code::KeyV),
                location: keyboard::Location::Standard,
                modifiers: Modifiers::COMMAND,
                text: None,
                repeat: false,
            }),
            Layout::new(&node),
            mouse::Cursor::Unavailable,
            &renderer,
            &mut Clipboard,
            &mut Shell::new(&mut messages),
            &viewport,
        );
        assert_eq!(messages, ["search term"]);
    }
}

#[tokio::test]
async fn keyboard_selection_copies_visible_text_to_primary() {
    #[derive(Default)]
    struct PrimaryClipboard(Option<String>);

    impl clipboard::Clipboard for PrimaryClipboard {
        fn read(&self, kind: clipboard::Kind) -> Option<String> {
            assert_eq!(kind, clipboard::Kind::Primary);
            self.0.clone()
        }

        fn write(&mut self, kind: clipboard::Kind, contents: String) {
            assert_eq!(kind, clipboard::Kind::Primary);
            self.0 = Some(contents);
        }
    }

    let renderer = <Renderer as Headless>::new(Font::DEFAULT, Pixels(16.0), Some("tiny-skia"))
        .await
        .expect("software renderer");
    let viewport = Rectangle::with_size(Size::new(400.0, 60.0));
    let home = keyboard::Key::Named(key::Named::Home);
    for secure in [false, true] {
        let mut view: Element<'_, String> = text_input("", "e\u{301}жX")
            .secure(secure)
            .on_input_maybe(Some(|value| value))
            .into();
        let widget = view.as_widget_mut();
        let mut tree = Tree::new(&*widget);
        input_state(&mut tree).focus();
        input_state(&mut tree).move_cursor_to(2);
        let node = widget.layout(
            &mut tree,
            &renderer,
            &layout::Limits::new(Size::ZERO, viewport.size()),
        );
        let mut clipboard = PrimaryClipboard::default();
        for event in [
            Event::Keyboard(keyboard::Event::ModifiersChanged(Modifiers::SHIFT)),
            Event::Keyboard(keyboard::Event::KeyPressed {
                key: home.clone(),
                modified_key: home.clone(),
                physical_key: key::Physical::Code(key::Code::Home),
                location: keyboard::Location::Standard,
                modifiers: Modifiers::SHIFT,
                text: None,
                repeat: false,
            }),
        ] {
            widget.update(
                &mut tree,
                &event,
                Layout::new(&node),
                mouse::Cursor::Unavailable,
                &renderer,
                &mut clipboard,
                &mut Shell::new(&mut Vec::new()),
                &viewport,
            );
        }
        assert_eq!(clipboard.0.as_deref(), (!secure).then_some("e\u{301}ж"));
    }
}

#[tokio::test]
async fn undo_and_redo_restore_text_and_selection_in_a_masked_input() {
    let renderer = <Renderer as Headless>::new(Font::DEFAULT, Pixels(16.0), Some("tiny-skia"))
        .await
        .expect("software renderer");
    let viewport = Rectangle::with_size(Size::new(400.0, 60.0));
    let view = |value: &str| -> Element<'static, String> {
        text_input("Token", value)
            .secure(true)
            .on_input_maybe(Some(|value| value))
            .into()
    };
    let mut tree = Tree::new(view("éx").as_widget());
    input_state(&mut tree).focus();
    input_state(&mut tree).select_range(2, 0);

    let mut dispatch = |value: &str, event: &Event| {
        let mut view = view(value);
        let widget = view.as_widget_mut();
        tree.diff(&*widget);
        let node = widget.layout(
            &mut tree,
            &renderer,
            &layout::Limits::new(Size::ZERO, viewport.size()),
        );
        let mut messages = Vec::new();
        let mut shell = Shell::new(&mut messages);
        widget.update(
            &mut tree,
            event,
            Layout::new(&node),
            mouse::Cursor::Unavailable,
            &renderer,
            &mut clipboard::Null,
            &mut shell,
            &viewport,
        );
        let status = shell.event_status();
        assert!(messages.len() <= 1);
        (messages.pop(), status)
    };

    let shortcut = |character: &str, code, modifiers| {
        let key = keyboard::Key::Character(character.into());
        Event::Keyboard(keyboard::Event::KeyPressed {
            key: key.clone(),
            modified_key: key,
            physical_key: key::Physical::Code(code),
            location: keyboard::Location::Standard,
            modifiers: Modifiers::CTRL | modifiers,
            text: None,
            repeat: false,
        })
    };
    let undo = shortcut("я", key::Code::KeyZ, Modifiers::NONE);
    let redo_shift = shortcut("Я", key::Code::KeyZ, Modifiers::SHIFT);
    let redo_y = shortcut("y", key::Code::KeyY, Modifiers::NONE);
    let commit = |value: &str| Event::InputMethod(input_method::Event::Commit(value.into()));

    for (before, event, after) in [
        ("éx", &commit("new"), Some("new")),
        ("new", &undo, Some("éx")),
        ("éx", &redo_shift, Some("new")),
        ("new", &undo, Some("éx")),
        ("éx", &redo_y, Some("new")),
        ("new", &undo, Some("éx")),
        ("éx", &commit("other"), Some("other")),
        ("other", &redo_y, None),
        ("", &undo, None), // The form cleared the input.
        ("", &commit("first"), Some("first")),
        ("first", &undo, Some("")),
        ("", &redo_y, Some("first")),
    ] {
        let (value, status) = dispatch(before, event);
        assert_eq!(value.as_deref(), after);
        assert_eq!(status, event::Status::Captured);
    }

    let alt_undo = shortcut("z", key::Code::KeyZ, Modifiers::ALT);
    assert_eq!(dispatch("first", &alt_undo), (None, event::Status::Ignored));
    let super_undo = shortcut("z", key::Code::KeyZ, Modifiers::LOGO);
    assert_eq!(
        dispatch("first", &super_undo),
        (Some(String::new()), event::Status::Captured)
    );
}

#[tokio::test]
async fn clicking_inside_scrolled_text_keeps_the_caret_at_the_click() {
    use iced::advanced::{
        renderer::{self, Renderer as _},
        text::Renderer as _,
    };
    let mut renderer = <Renderer as Headless>::new(Font::DEFAULT, Pixels(16.0), Some("tiny-skia"))
        .await
        .expect("software renderer");
    // The built-in font also renders on headless systems without text fonts.
    let value: String = [
        Renderer::CHECKMARK_ICON,
        Renderer::ARROW_DOWN_ICON,
        Renderer::SCROLL_LEFT_ICON,
    ]
    .into_iter()
    .cycle()
    .take(120)
    .collect();
    let mut view: Element<'_, String> = text_input("", &value)
        .font(Renderer::ICON_FONT)
        .on_input_maybe(Some(|text| text))
        .into();
    let widget = view.as_widget_mut();
    let mut tree = Tree::new(&*widget);
    input_state(&mut tree).focus();
    let viewport = Rectangle::with_size(Size::new(200.0, 60.0));
    let node = widget.layout(
        &mut tree,
        &renderer,
        &layout::Limits::new(Size::ZERO, viewport.size()),
    );
    let layout = Layout::new(&node);
    let bounds = layout.child(0).bounds();
    let mut dispatch = |event: Event, position| {
        let mut messages = Vec::new();
        let mut shell = Shell::new(&mut messages);
        widget.update(
            &mut tree,
            &event,
            layout,
            mouse::Cursor::Available(position),
            &renderer,
            &mut clipboard::Null,
            &mut shell,
            &viewport,
        );
        let iced::advanced::InputMethod::Enabled { cursor, .. } = shell.input_method() else {
            return None;
        };
        renderer.reset(viewport);
        widget.draw(
            &tree,
            &mut renderer,
            &iced::Theme::Dark,
            &renderer::Style::default(),
            layout,
            mouse::Cursor::Available(position),
            &viewport,
        );
        let pixels = renderer.screenshot(Size::new(200, 60), 1.0, iced::Color::BLACK);
        // Keep a strip of glyphs away from all the click positions.
        let strip: Vec<_> = pixels
            .chunks_exact(200 * 4)
            .skip(bounds.y as usize)
            .take(bounds.height as usize)
            .flat_map(|row| row[55 * 4..80 * 4].iter().copied())
            .collect();
        Some((cursor.x, strip))
    };
    let redraw = || {
        Event::Window(iced::window::Event::RedrawRequested(
            iced::time::Instant::now(),
        ))
    };
    let (end, original) = dispatch(redraw(), bounds.center()).unwrap();
    assert!(end > bounds.center_x());
    assert!(original.chunks_exact(4).any(|pixel| pixel[0] > 100));
    for x in [
        bounds.center_x(),
        bounds.x + 25.0,
        bounds.x + bounds.width - 30.0,
    ] {
        let point = iced::Point::new(x, bounds.center_y());
        dispatch(
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
            point,
        );
        let (caret, strip) = dispatch(redraw(), point).unwrap();
        assert!(strip == original, "visible text moved after click at {x}");
        assert!((caret - x).abs() < 9.0, "click at {x}, caret at {caret}");
        dispatch(
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
            point,
        );
    }
    for (key, code, expected) in [
        (key::Named::Home, key::Code::Home, bounds.x),
        (key::Named::End, key::Code::End, end),
    ] {
        dispatch(
            Event::Keyboard(keyboard::Event::KeyPressed {
                key: keyboard::Key::Named(key),
                modified_key: keyboard::Key::Named(key),
                physical_key: key::Physical::Code(code),
                location: keyboard::Location::Standard,
                modifiers: Modifiers::NONE,
                text: None,
                repeat: false,
            }),
            bounds.center(),
        );
        let (caret, _) = dispatch(redraw(), bounds.center()).unwrap();
        assert!(
            (caret - expected).abs() <= 1.0,
            "caret after {key:?} at {caret}"
        );
    }
}
