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

#[cfg(target_os = "linux")]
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
