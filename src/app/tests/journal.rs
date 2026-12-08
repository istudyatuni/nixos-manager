use std::{fs, io};

use fluent_bundle::FluentArgs;
use iced::{
    Event, Rectangle, Size, Vector,
    advanced::{Layout, Shell, clipboard, mouse, overlay},
};

use super::support::{Labels, boot_with_cache, headless, layout};
use crate::{
    app::Message,
    command_runner::LogLine,
    session_log::archive,
    ui::{icon, screens::overview::Message as Overview},
};

#[tokio::test]
async fn journal_history_opens_from_the_header_and_keeps_live_output() -> io::Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path();
    for (name, archived_date, actions) in [
        ("old", "2000-01-01T00:00:00Z", "[]"),
        (
            "new",
            "2000-01-02T00:00:00Z",
            r#"[{"action":"clean","failed":true}]"#,
        ),
    ] {
        fs::write(
            path.join(format!("{name}.log")),
            format!("$ {name}\noutput\n"),
        )?;
        fs::write(
            path.join(format!("{name}.json")),
            format!(r#"{{"datetime":"{archived_date}", "actions_history":{actions}}}"#),
        )?;
    }
    for day in 1..=8 {
        fs::write(path.join(format!("dec-{day}.log")), "output\n")?;
        fs::write(
            path.join(format!("dec-{day}.json")),
            format!(r#"{{"datetime":"1999-12-{day:02}T00:00:00Z","actions_history":[]}}"#),
        )?;
    }
    let mut app = boot_with_cache(Ok(None));
    let current = path.join("current.json");
    app.current_session_history = Some(current.clone());
    let append = |text: &str| {
        Message::CommandLogs(vec![LogLine {
            text: text.into(),
            is_command: false,
            failure: None,
        }])
    };
    let _ = app.update(append("live before"));
    let renderer = headless().await;
    let size = Size::new(560.0 / 1.5, 420.0 / 1.5);
    let viewport = Rectangle::with_size(size);
    let click = [
        Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
        Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
    ];
    let mut messages = Vec::new();
    let trigger = {
        let mut view = app.view();
        let (mut tree, node, labels) = layout(&mut view, &renderer, size);
        let trigger = labels.bounds(icon::glyph("history"));
        assert!(labels.bounds(icon::glyph("search")).x < trigger.x);
        assert!(trigger.x < labels.bounds(icon::glyph("copy")).x);
        assert!(!app.overview.journal_history.menu_open());
        for event in &click {
            view.as_widget_mut().update(
                &mut tree,
                event,
                Layout::new(&node),
                mouse::Cursor::Available(trigger.center()),
                &renderer,
                &mut clipboard::Null,
                &mut Shell::new(&mut messages),
                &viewport,
            );
        }
        trigger
    };
    assert!(matches!(
        messages.as_slice(),
        [Message::Overview(Overview::OpenJournalHistory)]
    ));
    let _ = app.update(messages.pop().unwrap());
    let sessions = archive::list(Some(&current))?;
    let expected_date = |key, index: usize| {
        let mut args = FluentArgs::new();
        args.set("timestamp", sessions[index].datetime.timestamp());
        app.i18n.with_args(key, &args)
    };
    let dates = [0, 1].map(|index| expected_date("overview-journal-history-date", index));
    let banner_label = expected_date("overview-journal-history-banner", 0);
    let output = sessions[0].read()?;
    let _ = app.update(Message::JournalHistoryListed(1, Some(sessions)));
    {
        let mut view = app.view();
        let (mut tree, node, _) = layout(&mut view, &renderer, size);
        let mut overlay = overlay::Nested::new(
            view.as_widget_mut()
                .overlay(
                    &mut tree,
                    Layout::new(&node),
                    &renderer,
                    &viewport,
                    Vector::ZERO,
                )
                .expect("history menu"),
        );
        let node = overlay.layout(&renderer, size);
        let layout = Layout::new(&node);
        let mut labels = Labels::default();
        overlay.operate(layout, &renderer, &mut labels);
        let item = labels.bounds(&dates[0]);
        assert!(item.y >= trigger.y + trigger.height);
        let (scroll, _) = labels.scroll_viewport.expect("scrollable history menu");
        assert!(scroll.y + scroll.height <= size.height);
        assert!(labels.bounds(&dates[1]).y < scroll.y + scroll.height);
        let errors = labels
            .text
            .iter()
            .find(|(label, _)| label.starts_with("Errors:"))
            .unwrap()
            .1;
        assert!(item.y < errors.y && errors.y < labels.bounds(&dates[1]).y);
        for event in &click {
            overlay.update(
                event,
                layout,
                mouse::Cursor::Available(item.center()),
                &renderer,
                &mut clipboard::Null,
                &mut Shell::new(&mut messages),
            );
        }
    }
    assert!(matches!(
        messages.as_slice(),
        [Message::Overview(Overview::SelectJournalHistory(0))]
    ));
    let _ = app.update(messages.pop().unwrap());
    let _ = app.update(Message::ArchivedJournalLoaded(2, Some(output)));
    let archived = Some("$ new\noutput");
    assert_eq!(app.overview.journal_text().as_deref(), archived);

    let _ = app.update(append("live during archive"));
    let _ = app.update(Message::Overview(Overview::ClearJournal));
    app.overview.set_journal_expanded(false);
    assert!(app.overview.journal_expanded);
    assert_eq!(app.overview.journal_text().as_deref(), archived);
    {
        let mut view = app.view();
        let (mut tree, node, labels) = layout(&mut view, &renderer, size);
        let date = labels.bounds(&banner_label);
        assert!(date.y > labels.bounds(icon::glyph("history")).y);
        let close = labels.bounds(icon::glyph("close"));
        assert!(close.x > date.x);
        let (output, _) = labels.scroll_viewport.expect("archived output");
        let banner = labels
            .containers
            .iter()
            .rev()
            .find(|bounds| bounds.contains(close.center()) && bounds.width == output.width)
            .expect("full-width archive banner");
        assert!(banner.height <= 28.0);
        assert!((banner.y + banner.height - output.y).abs() < 0.1);
        for event in &click {
            view.as_widget_mut().update(
                &mut tree,
                event,
                Layout::new(&node),
                mouse::Cursor::Available(close.center()),
                &renderer,
                &mut clipboard::Null,
                &mut Shell::new(&mut messages),
                &viewport,
            );
        }
    }
    assert!(matches!(
        messages.as_slice(),
        [Message::Overview(Overview::CloseArchivedJournal)]
    ));
    let _ = app.update(messages.pop().unwrap());
    let _ = app.update(Message::ArchivedJournalLoaded(2, Some(Vec::new())));
    assert!(!app.overview.journal_history.is_viewing());
    assert_eq!(
        app.overview.journal_text().as_deref(),
        Some("live before\nlive during archive")
    );
    Ok(())
}
