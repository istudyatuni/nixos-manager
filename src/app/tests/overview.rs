use iced::{
    Event, Point, Rectangle, Size, Vector,
    advanced::{Layout, Shell, clipboard, mouse},
};

use crate::{
    app::Message,
    attic,
    command_runner::LogLine,
    config::Config,
    git,
    i18n::LanguagePreference,
    rebuild,
    ui::{
        icon,
        screens::{Screen, cache_settings, overview},
    },
};

use super::support::{boot_with_cache, headless, layout};

#[test]
fn rebuild_steps_start_unchecked_and_keep_the_user_selection_after_download() {
    let mut app = boot_with_cache(Ok(None));
    assert!(!app.steps.boot && !app.steps.activate);

    for (boot, activate) in [(true, false), (false, true), (true, true), (false, false)] {
        let _ = app.update(Message::Overview(overview::Message::SetBoot(boot)));
        let _ = app.update(Message::Overview(overview::Message::SetActivate(activate)));
        for change in [git::DownloadChange::Updated, git::DownloadChange::Unchanged] {
            let _ = app.update(Message::Downloaded(Ok((
                git::WorkingCopy::default(),
                change,
            ))));
            assert_eq!((app.steps.boot, app.steps.activate), (boot, activate));
        }
    }
}

#[test]
fn journal_keeps_previous_output_and_collapses_only_after_successful_downloads_and_rebuilds() {
    let mut app = boot_with_cache(Ok(None));
    let config = Config {
        repository: "https://github.com/example/config".into(),
        ..Config::default()
    };
    app.config = Some(config.clone());
    app.git_available = true;
    assert!(!app.overview.journal_expanded);
    let _ = app.update(Message::CommandLogs(vec![LogLine {
        text: "previous output".into(),
        is_command: false,
        failure: None,
    }]));

    for result in [
        Ok((git::WorkingCopy::default(), git::DownloadChange::Updated)),
        Ok((git::WorkingCopy::default(), git::DownloadChange::Unchanged)),
        Err(git::Error::LocalChanges),
    ] {
        let success = result.is_ok();
        let _ = app.update(Message::Overview(overview::Message::Download));
        assert!(app.overview.journal_expanded);
        let _ = app.update(Message::Downloaded(result));
        assert_eq!(app.overview.journal_expanded, !success);
        assert_eq!(
            app.overview.journal_text().as_deref(),
            Some("previous output")
        );
    }

    for outcome in [
        Ok(()),
        Err(rebuild::Error::Exited(1)),
        Err(rebuild::Error::Interrupted),
    ] {
        app.overview.journal_expanded = false;
        let steps = rebuild::Steps::default();
        let _ = app.start_run(
            rebuild::Request::Repository {
                config: Box::new(config.clone()),
                steps,
                cached: None,
            },
            steps,
        );
        assert!(app.overview.journal_expanded);
        assert_eq!(
            app.overview.journal_text().as_deref(),
            Some("previous output")
        );
        let _ = app.update(Message::Rebuild(rebuild::Event::Started(
            rebuild::Step::Activate,
        )));
        assert!(app.overview.journal_expanded);
        let _ = app.update(Message::Rebuild(rebuild::Event::Finished(outcome)));
        assert_eq!(app.overview.journal_expanded, outcome.is_err());
        assert_eq!(
            app.overview.journal_text().as_deref(),
            Some("previous output")
        );
    }
}

#[test]
fn repository_settings_keep_logs_until_manually_cleared() {
    let mut app = boot_with_cache(Ok(None));
    let config = Config {
        repository: "https://github.com/example/config".into(),
        branch: "main".into(),
        ..Config::default()
    };
    app.config = Some(config.clone());
    let log = |text: &str| {
        Message::CommandLogs(vec![LogLine {
            text: text.into(),
            is_command: false,
            failure: None,
        }])
    };
    let _ = app.update(log("before settings"));
    let _ = app.update(Message::Saved(Ok(Config {
        branch: "next".into(),
        ..config
    })));
    let _ = app.update(log("after settings"));
    assert_eq!(
        app.overview.journal_text().as_deref(),
        Some("before settings\nafter settings")
    );

    let _ = app.update(Message::Overview(overview::Message::ClearJournal));
    assert!(!app.overview.has_journal());
    let _ = app.update(log("after clear"));
    assert_eq!(app.overview.journal_text().as_deref(), Some("after clear"));
}

#[test]
fn journal_collapses_after_successful_cache_connection() {
    use cache_settings::Message as CacheMessage;

    let mut app = boot_with_cache(Ok(None));
    app.screen = Screen::CacheSettings(Box::new(cache_settings::State::new(None, true)));
    let expiration = attic::now() + chrono::TimeDelta::days(2);
    let token = attic::tests::jwt(
        expiration.timestamp(),
        serde_json::json!({ "main": { "r": 1 } }),
    );
    for message in [
        CacheMessage::UrlChanged("https://cache.example.org".into()),
        CacheMessage::TokenChanged(token),
        CacheMessage::CacheSelected("main".into()),
    ] {
        let _ = app.update(Message::CacheSettings(message));
    }
    assert!(!app.overview.journal_expanded);

    for result in [
        Err(attic::Failure {
            stage: attic::Stage::ApplyCache,
            kind: attic::FailureKind::ConfigWrite,
        }),
        Ok(attic::Metadata {
            cache_name: "main".into(),
            cache_expiration: expiration,
            server_url: "https://cache.example.org/".into(),
            server_name: attic::DEFAULT_SERVER_NAME.into(),
            extra: Default::default(),
        }),
    ] {
        assert_eq!(
            app.update(Message::CacheSettings(CacheMessage::Connect))
                .units(),
            1
        );
        assert!(app.overview.journal_expanded);
        let failed = result.is_err();
        let _ = app.update(Message::CacheConnected(result));
        assert_eq!(app.overview.journal_expanded, failed);
    }
}

#[tokio::test]
async fn header_shows_the_sleep_indicator_only_while_inhibited() {
    let mut app = boot_with_cache(Ok(None));
    app.rebuild = Some(rebuild::Run::new(rebuild::Steps::default(), false));
    let renderer = headless().await;
    let size = Size::new(560.0, 420.0);
    for (event, visible) in [
        (rebuild::Event::Started(rebuild::Step::Build), false),
        (rebuild::Event::SleepInhibited(true), true),
        (rebuild::Event::SleepInhibited(false), false),
    ] {
        let _ = app.update(Message::Rebuild(event));
        let labels = layout(&mut app.view(), &renderer, size).2;
        let glyph = icon::glyph("coffee");
        assert_eq!(labels.contains(glyph), visible);
        if visible {
            let title = labels.bounds(&app.title());
            assert!(labels.bounds(glyph).x >= title.x + title.width);
        }
    }
}

#[tokio::test]
async fn configuration_build_notice_is_visible_over_settings_only_during_build() {
    let mut app = boot_with_cache(Ok(None));
    app.set_language(LanguagePreference::Russian);
    app.rebuild = Some(rebuild::Run::new(rebuild::Steps::default(), false));
    let renderer = headless().await;
    let size = Size::new(800.0, 540.0);
    let _ = app.update(Message::OpenSettings);
    assert!(matches!(app.screen, Screen::Settings(_)));

    let build = "Сборка конфигурации";
    for (event, visible) in [
        (rebuild::Event::Started(rebuild::Step::Inspect), false),
        (rebuild::Event::Started(rebuild::Step::Build), true),
        (rebuild::Event::Started(rebuild::Step::Activate), false),
    ] {
        let _ = app.update(Message::Rebuild(event));
        let labels = layout(&mut app.view(), &renderer, size).2;
        assert_eq!(labels.contains(build), visible);
        if visible {
            let (label, bounds) = labels.text.last().unwrap();
            assert!(label.contains(build) && label.ends_with('…'));
            assert!((0.0..32.0).contains(&bounds.x));
            assert!(bounds.y + bounds.height > size.height - 32.0);

            for (total, bytes_per_second, notice) in [
                (None, None, "Сборка конфигурации… ↓ 30 МиБ"),
                (Some(300 << 20), None, "Сборка конфигурации… ↓ 30 / 300 МиБ"),
                (
                    None,
                    Some(512 << 10),
                    "Сборка конфигурации… ↓ 30 МиБ · 512 КиБ/с",
                ),
                (
                    Some(300 << 20),
                    Some(25 << 19),
                    "Сборка конфигурации… ↓ 30 / 300 МиБ · 12,5 МиБ/с",
                ),
                (None, Some(0), "Сборка конфигурации… ↓ 30 МиБ · 0 Б/с"),
            ] {
                let progress = rebuild::DownloadProgress {
                    downloaded: 30 << 20,
                    total,
                    bytes_per_second,
                };
                let _ = app.update(Message::Rebuild(rebuild::Event::DownloadProgress(Some(
                    progress,
                ))));
                let labels = layout(&mut app.view(), &renderer, size).2;
                let (label, bounds) = labels.text.last().unwrap();
                assert_eq!(label.replace(['\u{2068}', '\u{2069}'], ""), notice);
                assert!((0.0..32.0).contains(&bounds.x));
                assert!(bounds.y + bounds.height > size.height - 32.0);
            }
            app.rebuild.as_mut().unwrap().interrupting = true;
            let labels = layout(&mut app.view(), &renderer, size).2;
            assert!(labels.text.last().unwrap().0.contains("Прерывание"));
            app.rebuild.as_mut().unwrap().interrupting = false;
            let _ = app.update(Message::Rebuild(rebuild::Event::DownloadProgress(None)));
            let labels = layout(&mut app.view(), &renderer, size).2;
            assert!(labels.text.last().unwrap().0.contains(build));
        }
    }
}

#[tokio::test]
async fn successful_rebuild_replaces_the_branch_status_until_the_next_download() {
    let mut app = boot_with_cache(Ok(None));
    app.config = Some(Config {
        repository: "https://github.com/example/config".into(),
        ..Config::default()
    });
    app.git_available = true;
    let renderer = headless().await;
    let size = Size::new(800.0, 600.0);
    let synced = app.i18n.text("overview-download-success");
    let unchanged = app.i18n.text("overview-download-unchanged");
    let journal = app.i18n.text("overview-journal-title");

    for (boot, activate, key) in [
        (false, false, "overview-rebuild-build-success"),
        (false, true, "overview-rebuild-activate-success"),
        (true, false, "overview-rebuild-boot-success"),
        (true, true, "overview-rebuild-switch-success"),
    ] {
        for (change, visible, replaced) in [
            (git::DownloadChange::Updated, &synced, &unchanged),
            (git::DownloadChange::Unchanged, &unchanged, &synced),
        ] {
            let _ = app.update(Message::Downloaded(Ok((
                git::WorkingCopy::default(),
                change,
            ))));
            let labels = layout(&mut app.view(), &renderer, size).2;
            assert!(labels.contains(visible));
            assert!(!labels.contains(replaced));
        }
        app.rebuild = Some(rebuild::Run::new(rebuild::Steps { boot, activate }, false));
        let _ = app.update(Message::Rebuild(rebuild::Event::Finished(Ok(()))));

        let success = app.i18n.text(key);
        let labels = layout(&mut app.view(), &renderer, size).2;
        assert!(!labels.contains(&unchanged));
        assert!(!labels.contains(&synced));
        assert!(labels.bounds(&success).y < labels.bounds(&journal).y);
        assert_eq!(
            labels
                .text
                .iter()
                .filter(|(label, _)| label == &success)
                .count(),
            1
        );

        let _ = app.update(Message::Overview(overview::Message::Download));
        let labels = layout(&mut app.view(), &renderer, size).2;
        assert!(labels.contains(&app.i18n.text("overview-download-running")));
        assert!(!labels.contains(&success));
    }
}

#[tokio::test]
async fn rebuild_error_replaces_download_status_above_the_journal() {
    let mut app = boot_with_cache(Ok(None));
    app.config = Some(Config {
        repository: "https://github.com/example/config".into(),
        ..Config::default()
    });
    app.git_available = true;
    let _ = app.update(Message::Downloaded(Ok((
        git::WorkingCopy::default(),
        git::DownloadChange::Updated,
    ))));
    app.rebuild = Some(rebuild::Run::new(rebuild::Steps::default(), false));
    let _ = app.update(Message::Rebuild(rebuild::Event::Finished(Err(
        rebuild::Error::MissingFlake,
    ))));
    assert_eq!(
        app.overview.rebuild_error.text(),
        app.i18n.text("overview-rebuild-missing-flake")
    );

    let renderer = headless().await;
    let size = Size::new(800.0, 600.0);
    for expanded in [false, true] {
        app.overview.set_journal_expanded(expanded);
        let labels = layout(&mut app.view(), &renderer, size).2;
        let download = labels.bounds(&app.i18n.text("overview-download"));
        let journal = labels.bounds(&app.i18n.text("overview-journal-title"));
        assert!(
            labels
                .focusables
                .iter()
                .any(|bounds| bounds.y > download.y + download.height
                    && bounds.y + bounds.height < journal.y)
        );
        assert!(!labels.contains(&app.i18n.text("overview-download-success")));
    }

    let _ = app.update(Message::Overview(overview::Message::Download));
    assert!(app.overview.rebuild_error.is_empty());
    let labels = layout(&mut app.view(), &renderer, size).2;
    assert!(labels.contains(&app.i18n.text("overview-download-running")));
}

#[tokio::test]
async fn journal_icons_keep_alignment_and_show_tooltips_above() {
    let mut app = boot_with_cache(Ok(None));
    app.set_language(LanguagePreference::Russian);
    app.rebuild = Some(rebuild::Run::new(rebuild::Steps::default(), true));
    let renderer = headless().await;

    for (size, expanded, toggle_label) in [
        (Size::new(800.0, 540.0), false, "Развернуть журнал"),
        (Size::new(560.0 / 1.5, 420.0 / 1.5), true, "Свернуть журнал"),
    ] {
        app.overview.journal_expanded = expanded;
        let mut view = app.view();
        let (mut tree, node, labels) = layout(&mut view, &renderer, size);
        let mut controls: Vec<_> = labels
            .containers
            .iter()
            .copied()
            .filter(|bounds| {
                [Size::new(34.0, 34.0), Size::new(28.0, 28.0)].contains(&bounds.size())
            })
            .collect();
        controls.dedup();
        let [toggle, interrupt, search, history, copy, clear] = controls.as_slice() else {
            panic!("Expected six journal icon buttons, found {controls:?}");
        };
        let heading = labels.bounds("Логи");
        let chevron = labels.bounds(icon::glyph(if expanded {
            "chevron_up"
        } else {
            "chevron_down"
        }));
        let chevron_offset = chevron.center_y() - toggle.center_y();
        let expected_offset = if expanded { 0.0 } else { 1.0 };

        assert!((chevron_offset - expected_offset).abs() < 0.5);
        assert!((interrupt.center_x() - size.width / 2.0).abs() < 1.0);
        assert!(toggle.x + toggle.width <= heading.x);
        assert!(heading.x + heading.width <= interrupt.x);
        assert!(interrupt.x + interrupt.width <= search.x);
        assert!(search.x + search.width <= history.x);
        assert!(history.x + history.width <= copy.x);
        assert!(copy.x + copy.width <= clear.x);
        assert!(clear.x + clear.width < size.width);

        let layout = Layout::new(&node);
        let viewport = Rectangle::with_size(size);
        let widget = view.as_widget_mut();
        for (bounds, label) in controls.iter().zip([
            toggle_label,
            "Прервать",
            "Поиск по логам (Ctrl+F)",
            "Посмотреть старые логи",
            "Скопировать логи",
            "Очистить логи",
        ]) {
            assert_eq!(bounds.center_y(), toggle.center_y());
            assert!(!labels.contains(label));
            let position = bounds.center();
            widget.update(
                &mut tree,
                &Event::Mouse(mouse::Event::CursorMoved { position }),
                layout,
                mouse::Cursor::Available(position),
                &renderer,
                &mut clipboard::Null,
                &mut Shell::new(&mut Vec::new()),
                &viewport,
            );
            let mut tooltip = widget
                .overlay(&mut tree, layout, &renderer, &viewport, Vector::ZERO)
                .expect("journal button tooltip on hover");
            let node = tooltip.as_overlay_mut().layout(&renderer, size);
            let mut label_layout = Layout::new(&node);
            while let Some(child) = label_layout.children().next() {
                label_layout = child;
            }
            let label_bounds = label_layout.bounds();
            assert!(label_bounds.width > 0.0);
            assert!(label_bounds.y + label_bounds.height <= bounds.y);
        }
    }
}

#[tokio::test]
async fn clicking_the_checkmark_toggles_the_checkbox() {
    let mut app = boot_with_cache(Ok(None));
    app.config = Some(Config {
        repository: "https://github.com/example/config".into(),
        ..Config::default()
    });
    let renderer = headless().await;
    let size = Size::new(800.0, 540.0);
    let mut view = app.view();
    let (mut tree, node, labels) = layout(&mut view, &renderer, size);
    let checkbox = labels.bounds(&app.i18n.text("overview-activate"));
    let center = Point::new(checkbox.x + 8.0, checkbox.center_y());
    let viewport = Rectangle::with_size(size);
    let mut messages = Vec::new();
    view.as_widget_mut().update(
        &mut tree,
        &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
        Layout::new(&node),
        mouse::Cursor::Available(center),
        &renderer,
        &mut clipboard::Null,
        &mut Shell::new(&mut messages),
        &viewport,
    );
    assert!(matches!(
        messages.as_slice(),
        [Message::Overview(overview::Message::SetActivate(true))]
    ));
}

#[tokio::test]
async fn compact_overview_keeps_actions_menu_to_the_left_of_download() {
    let mut app = boot_with_cache(Ok(None));
    app.config = Some(Config {
        repository: "https://github.com/example/config".into(),
        ..Config::default()
    });
    let renderer = headless().await;
    let labels = layout(&mut app.view(), &renderer, Size::new(320.0, 360.0)).2;
    let trigger = labels.bounds(icon::glyph("menu"));
    let download = labels.bounds(&app.i18n.text("overview-download"));
    assert!(trigger.x + trigger.width <= download.x);
    assert!(trigger.y <= download.center().y && download.center().y <= trigger.y + trigger.height);
}

#[tokio::test]
async fn expanded_journal_uses_the_available_height_in_a_narrow_window() {
    let mut app = boot_with_cache(Ok(None));
    app.config = Some(Config {
        repository: "https://github.com/example/config".into(),
        ..Config::default()
    });
    app.overview.set_journal_expanded(true);
    let _ = app.update(Message::CommandLogs(
        (0..100)
            .map(|index| LogLine {
                text: format!("Log line {index}"),
                is_command: false,
                failure: None,
            })
            .collect(),
    ));
    let renderer = headless().await;
    let size = Size::new(560.0 / 1.5, 800.0 / 1.5);
    let (_, _, labels) = layout(&mut app.view(), &renderer, size);
    let (output, _) = labels.scroll_viewport.expect("scrollable journal output");
    let padding = crate::ui::style::spacing::LG * 2.0;
    assert!((output.y + output.height + padding - size.height).abs() < 1.0);

    let low_window = Size::new(size.width, 490.0);
    let (_, _, labels) = layout(&mut app.view(), &renderer, low_window);
    let (output, _) = labels.scroll_viewport.expect("scrollable journal output");
    assert!(output.height >= 230.0);
    assert!(output.y + output.height + padding > low_window.height);
}

#[tokio::test]
async fn journal_search_button_opens_and_closes_search() {
    let mut app = boot_with_cache(Ok(None));
    let renderer = headless().await;
    let size = Size::new(800.0, 540.0);
    let viewport = Rectangle::with_size(size);

    for search_open in [true, false] {
        let mut view = app.view();
        let (mut tree, node, labels) = layout(&mut view, &renderer, size);
        let cursor = mouse::Cursor::Available(labels.bounds(icon::glyph("search")).center());
        let mut messages = Vec::new();
        for event in [
            mouse::Event::ButtonPressed(mouse::Button::Left),
            mouse::Event::ButtonReleased(mouse::Button::Left),
        ] {
            view.as_widget_mut().update(
                &mut tree,
                &Event::Mouse(event),
                Layout::new(&node),
                cursor,
                &renderer,
                &mut clipboard::Null,
                &mut Shell::new(&mut messages),
                &viewport,
            );
        }
        drop(view);

        assert_eq!(messages.len(), 1);
        let _ = app.update(messages.pop().unwrap());
        let (_, _, labels) = layout(&mut app.view(), &renderer, size);
        assert_eq!(labels.inputs.len(), usize::from(search_open));
        assert!(app.overview.journal_expanded);
    }
}

#[tokio::test]
async fn ctrl_f_opens_search_when_journal_is_collapsed() {
    use iced::{advanced::subscription, event, futures::StreamExt, keyboard, window};

    let mut app = boot_with_cache(Ok(None));
    assert!(!app.overview.journal_expanded);

    let key = keyboard::Key::Character("f".into());
    let interaction = subscription::Event::Interaction {
        window: window::Id::unique(),
        event: Event::Keyboard(keyboard::Event::KeyPressed {
            key: key.clone(),
            modified_key: key,
            physical_key: keyboard::key::Physical::Code(keyboard::key::Code::KeyF),
            location: keyboard::Location::Standard,
            modifiers: keyboard::Modifiers::CTRL,
            text: None,
            repeat: false,
        }),
        status: event::Status::Ignored,
    };
    let messages: Vec<_> = iced::futures::stream::select_all(
        subscription::into_recipes(app.subscription())
            .into_iter()
            .map(|recipe| {
                recipe.stream(Box::pin(iced::futures::stream::iter([interaction.clone()])))
            }),
    )
    .collect()
    .await;
    let [message] = <[Message; 1]>::try_from(messages)
        .unwrap_or_else(|_| panic!("expected one message from Ctrl+F"));

    let _ = app.update(message);
    assert!(app.overview.journal_expanded);
    let renderer = headless().await;
    let (_, _, labels) = layout(&mut app.view(), &renderer, Size::new(800.0, 540.0));
    assert_eq!(labels.inputs.len(), 1);
}

#[tokio::test]
async fn shift_enter_navigates_backward_in_journal_search() {
    use crate::ui::screens::overview::SearchAction;
    use iced::{
        advanced::widget::operation::focusable,
        keyboard::{self, key},
    };

    let mut app = boot_with_cache(Ok(None));
    app.overview.append_journal([LogLine {
        text: "hit hit hit".into(),
        is_command: false,
        failure: None,
    }]);
    let search = |action| Message::Overview(overview::Message::SearchJournal(action));
    let _ = app.update(search(SearchAction::Open));
    let _ = app.update(search(SearchAction::Query("hit".into())));
    let renderer = headless().await;
    let size = Size::new(800.0, 540.0);
    let mut view = app.view();
    let (mut tree, node, _) = layout(&mut view, &renderer, size);
    let widget = view.as_widget_mut();
    let layout = Layout::new(&node);
    widget.operate(
        &mut tree,
        layout,
        &renderer,
        &mut focusable::focus::<()>("journal-search".into()),
    );

    let mut messages = Vec::new();
    for modifiers in [keyboard::Modifiers::SHIFT, keyboard::Modifiers::NONE] {
        let enter = keyboard::Key::Named(key::Named::Enter);
        widget.update(
            &mut tree,
            &Event::Keyboard(keyboard::Event::KeyPressed {
                key: enter.clone(),
                modified_key: enter,
                modifiers,
                physical_key: key::Physical::Code(key::Code::Enter),
                location: keyboard::Location::Standard,
                repeat: false,
                text: None,
            }),
            layout,
            mouse::Cursor::Unavailable,
            &renderer,
            &mut clipboard::Null,
            &mut Shell::new(&mut messages),
            &Rectangle::with_size(size),
        );
    }
    assert!(matches!(
        messages.as_slice(),
        [
            Message::Overview(overview::Message::SearchJournal(SearchAction::Previous)),
            Message::Overview(overview::Message::SearchJournal(SearchAction::Next)),
        ]
    ));
}

#[tokio::test]
async fn journal_search_input_keeps_its_width_when_the_match_number_grows() {
    use crate::ui::screens::overview::SearchAction;

    let renderer = headless().await;
    for size in [Size::new(800.0, 540.0), Size::new(373.0, 280.0)] {
        let mut app = boot_with_cache(Ok(None));
        app.overview.append_journal([LogLine {
            is_command: false,
            text: "x".repeat(10),
            failure: None,
        }]);
        let search = |action| Message::Overview(overview::Message::SearchJournal(action));
        let _ = app.update(search(SearchAction::Open));
        let _ = app.update(search(SearchAction::Query("x".into())));
        for _ in 1..9 {
            let _ = app.update(search(SearchAction::Next));
        }
        let before = layout(&mut app.view(), &renderer, size).2;
        let _ = app.update(search(SearchAction::Next));
        let after = layout(&mut app.view(), &renderer, size).2;
        for (layout, expected) in [(&before, "9 / 10"), (&after, "10 / 10")] {
            assert!(
                layout
                    .text
                    .iter()
                    .any(|(label, _)| { label.replace(['\u{2068}', '\u{2069}'], "") == expected })
            );
        }
        assert_eq!(before.inputs[0], after.inputs[0]);
        assert_eq!(
            before.bounds(icon::glyph("chevron_down")),
            after.bounds(icon::glyph("chevron_down"))
        );
    }
}

#[tokio::test]
async fn journal_search_scrolls_to_each_match_in_a_wrapped_line() {
    use crate::ui::{screens::overview::SearchAction, style::spacing};
    let mut app = boot_with_cache(Ok(None));
    app.overview.append_journal([LogLine {
        is_command: false,
        text: format!("start {} START", "word ".repeat(1200)),
        failure: None,
    }]);
    let search = |action| Message::Overview(overview::Message::SearchJournal(action));
    let renderer = headless().await;
    let size = Size::new(800.0, 540.0);
    let mut tree = layout(&mut app.view(), &renderer, size).0;
    let mut render = |app: &crate::app::App| {
        let mut view = app.view();
        let widget = view.as_widget_mut();
        tree.diff(&*widget);
        let limits = iced::advanced::layout::Limits::new(Size::ZERO, size);
        let node = widget.layout(&mut tree, &renderer, &limits);
        let mut labels = super::support::Labels::default();
        widget.operate(&mut tree, Layout::new(&node), &renderer, &mut labels);
        labels
    };

    let _ = app.update(search(SearchAction::Open));
    assert!(app.overview.journal_expanded);
    let opened = render(&app);
    let input = opened.inputs[0];
    let (viewport, _) = opened.scroll_viewport.unwrap();
    assert!(input.y >= opened.bounds(icon::glyph("search")).y);
    assert!(input.y + input.height <= viewport.y);
    let button = |name| {
        let center = opened.bounds(icon::glyph(name)).center();
        opened
            .containers
            .iter()
            .find(|bounds| bounds.center() == center && bounds.width == bounds.height)
            .unwrap()
    };
    let next = button("chevron_down");
    let close = button("close");
    let (_, count) = opened
        .text
        .iter()
        .find(|(label, _)| label.contains(" / "))
        .unwrap();
    assert_eq!(input.x, viewport.x + spacing::SM);
    assert!(input.x + input.width < next.x);
    assert_eq!(count.x - (next.x + next.width), spacing::MD);
    assert!(count.x + count.width < close.x);
    assert_eq!(
        close.x + close.width,
        viewport.x + viewport.width - spacing::SM
    );

    let _ = app.update(search(SearchAction::Query("start".into())));
    assert_eq!(render(&app).scroll_viewport.unwrap().1.y, 0.0);
    let _ = app.update(search(SearchAction::Next));
    assert!(render(&app).scroll_viewport.unwrap().1.y > viewport.height);
    let _ = app.update(search(SearchAction::Previous));
    assert_eq!(render(&app).scroll_viewport.unwrap().1.y, 0.0);

    let _ = app.update(search(SearchAction::Close));
    assert!(render(&app).inputs.is_empty());
}
