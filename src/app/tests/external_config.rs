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
async fn successful_save_with_history_failure_can_be_reopened_without_a_second_write() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config");
    std::fs::write(&path, "A=original").unwrap();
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
        Field::Value,
        "saved".into(),
    )));
    let _ = app.update(Message::ExternalConfig(Editor::Save));
    std::fs::write(&path, "A=saved").unwrap();
    let _ = app.update(Message::ExternalConfig(Editor::Saved(Ok(false))));
    assert_eq!(state(&app).error, Some("external-saved-history-error"));
    assert!(!state(&app).dirty() && !state(&app).can_save());
    let _ = app.update(Message::ExternalConfig(Editor::Open(opened)));
    let _ = app.update(Message::ExternalConfig(Editor::Loaded(
        external_config::open(path).await,
    )));
    assert!(state(&app).editable());
    assert!(!state(&app).dirty());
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
