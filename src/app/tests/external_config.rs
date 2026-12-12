use iced::{Size, window};

use super::support::{boot_with_cache, headless, layout};
use crate::{
    app::{App, Message},
    external_config::{self, env::Field},
    ui::screens::{
        Screen,
        external_config::{Message as Editor, State, Target},
        overview,
    },
};

fn state(app: &App) -> &State {
    match &app.screen {
        Screen::ExternalConfig(s) => s,
        _ => panic!("expected editor"),
    }
}

#[tokio::test]
async fn dirty_edits_survive_dismissal_switches_failed_saves_and_window_close() {
    let mut app = boot_with_cache(Ok(None));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config");
    std::fs::write(&path, "A=before").unwrap();
    let path = path.to_str().unwrap();
    let _ = app.update(Message::Overview(overview::Message::OpenExternalConfig));
    let _ = app.update(Message::ExternalConfig(Editor::HistoryLoaded(Ok(vec![
        path.into(),
    ]))));
    let _ = app.update(Message::ExternalConfig(Editor::Open(path.into())));
    let _ = app.update(Message::ExternalConfig(Editor::Loaded(
        external_config::open(path.into()).await,
    )));
    let edit = |s: &str| Message::ExternalConfig(Editor::Edit(0, Field::Value, s.into()));
    let _ = app.update(edit("after"));
    assert!(state(&app).can_save());
    let _ = app.update(Message::ExternalConfig(Editor::History(true)));
    let _ = app.update(Message::DismissDialog);
    assert!(!state(&app).history_open);
    let _ = app.update(Message::DismissDialog);
    assert!(state(&app).dirty() && state(&app).confirm.is_none());
    let _ = app.update(Message::ExternalConfig(Editor::Cancel));
    assert!(matches!(state(&app).confirm, Some(Target::Close)));
    let _ = app.update(Message::ExternalConfig(Editor::Keep));
    let _ = app.update(Message::ExternalConfig(Editor::Path("/another".into())));
    assert!(!state(&app).can_save());
    let _ = app.update(Message::ExternalConfig(Editor::Open("/another".into())));
    assert!(matches!(state(&app).confirm, Some(Target::File(_))));
    let _ = app.update(Message::ExternalConfig(Editor::Keep));
    assert_eq!(state(&app).path, path);
    let _ = app.update(Message::ExternalConfig(Editor::Save));
    let _ = app.update(Message::WindowCloseRequested(window::Id::unique()));
    let _ = app.update(Message::ExternalConfig(Editor::Saved(Err(
        "external-auth-error",
    ))));
    assert!(matches!(state(&app).confirm, Some(Target::Window(_))));
    let _ = app.update(Message::ExternalConfig(Editor::Keep));
    assert!(state(&app).dirty() && state(&app).can_save());
    let _ = app.update(edit("before"));
    assert!(!state(&app).dirty());
    let _ = app.update(Message::DismissDialog);
    assert!(matches!(app.screen, Screen::Overview));
}

#[tokio::test]
async fn closing_a_file_clears_the_editor_and_keeps_history() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.env");
    std::fs::write(&path, "A=original").unwrap();
    let file = external_config::open(path.clone()).await.unwrap();
    let path = path.to_str().unwrap();
    let mut app = boot_with_cache(Ok(None));
    for dirty in [false, true] {
        app.screen = Screen::ExternalConfig(Box::new(State {
            path: path.into(),
            opened: path.into(),
            file: Some(file.clone()),
            recent: vec![path.into()],
            ..State::default()
        }));
        if dirty {
            let _ = app.update(Message::ExternalConfig(Editor::Edit(
                0,
                Field::Value,
                "changed".into(),
            )));
            let _ = app.update(Message::ExternalConfig(Editor::CloseFile));
            assert!(matches!(state(&app).confirm, Some(Target::CloseFile)));
            let _ = app.update(Message::ExternalConfig(Editor::Keep));
            assert!(state(&app).dirty() && state(&app).can_save());
        }
        let _ = app.update(Message::ExternalConfig(Editor::CloseFile));
        if dirty {
            let _ = app.update(Message::ExternalConfig(Editor::Discard));
        }
        let editor = state(&app);
        assert!(editor.path.is_empty() && editor.opened.is_empty());
        assert!(editor.file.is_none() && editor.confirm.is_none());
        assert_eq!(editor.recent, [path]);
        assert!(!editor.can_save());
    }
}

#[tokio::test]
async fn footer_stays_visible_with_many_entries() {
    let mut app = boot_with_cache(Ok(None));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("many");
    std::fs::write(
        &path,
        (0..100)
            .map(|i| format!("KEY_{i}=value\n"))
            .collect::<String>(),
    )
    .unwrap();
    app.screen = Screen::ExternalConfig(Box::new(State {
        file: Some(external_config::open(path).await.unwrap()),
        ..State::default()
    }));
    let renderer = headless().await;
    for size in [Size::new(560.0, 420.0), Size::new(800.0, 540.0)] {
        let labels = layout(&mut app.view(), &renderer, size).2;
        let save = labels.bounds("Save");
        let (viewport, _) = labels.scroll_viewport.unwrap();
        assert!(save.y >= viewport.y + viewport.height);
        assert!(save.y + save.height <= size.height);
    }
}

#[tokio::test]
async fn saving_keeps_the_file_open_for_further_edits_even_if_history_fails() {
    use nixos_manager_apply_protocol::config_file::Replacement;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config");
    let opened = path.to_str().unwrap().to_owned();
    let mut app = boot_with_cache(Ok(None));
    app.screen = Screen::ExternalConfig(Box::new(State {
        file: Some(external_config::open(path.clone()).await.unwrap()),
        path: opened.clone(),
        opened: opened.clone(),
        ..State::default()
    }));
    let _ = app.update(Message::ExternalConfig(Editor::Edit(
        0,
        Field::Name,
        "A".into(),
    )));
    for (value, history_ok) in [("first", true), ("second", false), ("third", true)] {
        let _ = app.update(Message::ExternalConfig(Editor::Edit(
            0,
            Field::Value,
            value.into(),
        )));
        assert!(state(&app).can_save());
        let file = state(&app).file.as_ref().unwrap();
        let request = Replacement {
            original: (*file.original).clone(),
            contents: file.document.as_ref().unwrap().render(),
        };
        let _ = app.update(Message::ExternalConfig(Editor::Save));
        let file = external_config::save(opened.clone(), request)
            .await
            .unwrap();
        let recent = history_ok.then(|| vec![opened.clone()]);
        let _ = app.update(Message::ExternalConfig(Editor::Saved(Ok(
            external_config::Saved { file, recent },
        ))));
        let editor = state(&app);
        assert_eq!(editor.path, opened);
        assert_eq!(editor.recent, [opened.as_str()]);
        assert_eq!(
            editor.error,
            (!history_ok).then_some("external-saved-history-error")
        );
        assert!(editor.editable() && !editor.dirty() && !editor.can_save());
        let expected = format!("A={value}\n");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), expected);
        assert_eq!(
            editor
                .file
                .as_ref()
                .unwrap()
                .document
                .as_ref()
                .unwrap()
                .render(),
            expected
        );
    }
    let _ = app.update(Message::ExternalConfig(Editor::CloseFile));
    assert!(state(&app).file.is_none());
}

#[tokio::test]
async fn history_extends_left_from_its_button_and_shows_the_forget_tooltip() {
    use super::support::Labels;
    use crate::ui::icon;
    use iced::{
        Color, Event, Rectangle, Theme, Vector,
        advanced::{
            Layout, Shell, clipboard, mouse, overlay,
            renderer::{self, Headless},
        },
    };

    let mut app = boot_with_cache(Ok(None));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("loaded.env");
    std::fs::write(&path, "KEY=value\n").unwrap();
    app.screen = Screen::ExternalConfig(Box::new(State {
        file: Some(external_config::open(path).await.unwrap()),
        recent: vec!["/configs/app.env".into()],
        history_open: true,
        ..State::default()
    }));
    let mut renderer = headless().await;
    let size = Size::new(800.0, 540.0);
    let mut view = app.view();
    let (mut tree, node, labels) = layout(&mut view, &renderer, size);
    let arrow = labels.bounds(icon::glyph("chevron_down")).center();
    let trigger = labels
        .containers
        .iter()
        .find(|r| r.width == 34.0 && r.contains(arrow))
        .expect("history button");
    let menu = view
        .as_widget_mut()
        .overlay(
            &mut tree,
            Layout::new(&node),
            &renderer,
            &Rectangle::with_size(size),
            Vector::ZERO,
        )
        .expect("history menu");
    let mut menu = overlay::Nested::new(menu);
    let node = menu.layout(&renderer, size);
    let layout = Layout::new(&node);
    let mut items = Labels::default();
    menu.operate(layout, &renderer, &mut items);
    let panel = items
        .containers
        .iter()
        .find(|r| r.width == 360.0)
        .expect("history panel");
    assert!((panel.x + panel.width - trigger.x - trigger.width).abs() < 1.0);
    let position = items.bounds(icon::glyph("trash")).center();
    assert!(
        labels.inputs.iter().any(|bounds| bounds.contains(position)),
        "the forget button should cover an editable field in this test"
    );
    let cursor = mouse::Cursor::Available(position);
    assert_eq!(
        menu.mouse_interaction(layout, cursor, &renderer),
        mouse::Interaction::Pointer
    );
    menu.update(
        &Event::Mouse(mouse::Event::CursorMoved { position }),
        layout,
        mouse::Cursor::Available(position),
        &renderer,
        &mut clipboard::Null,
        &mut Shell::new(&mut Vec::new()),
    );
    let hovered = menu.layout(&renderer, size);
    let hovered = Layout::new(&hovered);
    assert_eq!(
        menu.mouse_interaction(hovered, cursor, &renderer),
        mouse::Interaction::Pointer,
        "the forget tooltip must keep the cursor on the menu button"
    );
    menu.draw(
        &mut renderer,
        &Theme::Dark,
        &renderer::Style::default(),
        hovered,
        cursor,
    );
    let pixels = renderer.screenshot(
        Size::new(size.width as u32, size.height as u32),
        1.0,
        Color::BLACK,
    );
    let above_menu = panel.y.floor() as usize * size.width as usize;
    assert!(
        pixels.as_chunks::<4>().0[..above_menu]
            .iter()
            .any(|p| p[0] > 0),
        "the tooltip should be visible above the menu"
    );
    let mut messages = Vec::new();
    for event in [
        mouse::Event::ButtonPressed(mouse::Button::Left),
        mouse::Event::ButtonReleased(mouse::Button::Left),
    ] {
        menu.update(
            &Event::Mouse(event),
            hovered,
            cursor,
            &renderer,
            &mut clipboard::Null,
            &mut Shell::new(&mut messages),
        );
    }
    assert!(
        matches!(messages.as_slice(), [Message::ExternalConfig(Editor::Forget(path))] if path == "/configs/app.env")
    );
}

#[tokio::test]
async fn path_button_icons_stay_centered_when_a_file_opens() {
    use crate::ui::icon;
    use iced::{
        Color, Rectangle, Theme,
        advanced::{
            Layout, mouse,
            renderer::{self, Headless, Renderer as _},
        },
    };

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.env");
    std::fs::write(&path, "KEY=value\n").unwrap();
    let file = external_config::open(path.clone()).await.unwrap();
    let path = path.to_str().unwrap();
    let mut app = boot_with_cache(Ok(None));
    let mut renderer = headless().await;
    for height in [720, 721] {
        let size = Size::new(1200, height);
        for scale in [0.75, 0.9, 1.0, 1.1, 1.25, 1.5, 2.0] {
            let viewport =
                Rectangle::with_size(Size::new(size.width as f32 / scale, height as f32 / scale));
            let _ = app.update(Message::WindowScale(scale));
            let offsets = [false, true].map(|opened| {
                app.screen = Screen::ExternalConfig(Box::new(State {
                    path: path.into(),
                    opened: if opened { path.into() } else { String::new() },
                    file: opened.then(|| file.clone()),
                    ..State::default()
                }));
                let mut view = app.view();
                let (tree, node, labels) = layout(&mut view, &renderer, viewport.size());
                renderer.reset(viewport);
                view.as_widget().draw(
                    &tree,
                    &mut renderer,
                    &Theme::Dark,
                    &renderer::Style::default(),
                    Layout::new(&node),
                    mouse::Cursor::Unavailable,
                    &viewport,
                );
                let pixels = renderer.screenshot(size, scale, Color::BLACK);
                let action = if opened { "close" } else { "check" };
                ["chevron_down", "folder_open", action].map(|name| {
                    let glyph = labels.bounds(icon::glyph(name));
                    let button = labels
                        .containers
                        .iter()
                        .find(|r| r.width == 34.0 && r.contains(glyph.center()))
                        .unwrap();
                    // exclude the border and measure the visible pixels inside the button
                    let xs = ((button.x + 3.0) * scale).ceil() as usize
                        ..((button.x + button.width - 3.0) * scale) as usize;
                    let ys = ((button.y + 3.0) * scale).ceil() as usize
                        ..((button.y + button.height - 3.0) * scale) as usize;
                    let mut ink = ys.filter(|&y| {
                        xs.clone()
                            .any(|x| pixels[(y * size.width as usize + x) * 4] > 45)
                    });
                    let top = ink.next().expect("visible icon");
                    let bottom = ink.next_back().unwrap_or(top);
                    let center = (top + bottom + 1) as f32 / 2.0;
                    center - (button.center_y() * scale).round()
                })
            });
            assert_eq!(
                &offsets[0][..2],
                &offsets[1][..2],
                "height {height}, scale {scale}"
            );
            assert!(
                offsets.iter().flatten().all(|offset| offset.abs() <= 0.5),
                "height {height}, scale {scale}: {offsets:?}"
            );
        }
    }
}
