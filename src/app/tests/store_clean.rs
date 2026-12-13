use iced::{
    Event, Rectangle, Size,
    advanced::{Layout, Shell, clipboard, mouse},
    widget::text_editor,
    window,
};

use super::support::{Labels, boot_with_cache, headless, layout};
use crate::{
    app::Message,
    config::Config,
    i18n::LanguagePreference,
    store_clean::{DiskUsage, Operation, Outcome},
    ui::{
        icon,
        screens::{
            Screen, overview,
            store_clean::{Cancellation, Message as Action, Run},
        },
    },
};

fn open() -> Message {
    Message::Overview(overview::Message::OpenStoreMaintenance)
}

#[tokio::test]
async fn disk_usage_percentage_uses_the_local_decimal_separator_and_rounding_thresholds() {
    let mut app = boot_with_cache(Ok(None));
    app.set_language(LanguagePreference::Russian);
    let renderer = headless().await;
    let size = Size::new(800.0, 540.0);
    let _ = app.update(open());
    let mut first_layout = None;
    for (used, expected) in [
        (0, "0%"),
        (9, "0%"),
        (10, "0,1%"),
        (16, "0,2%"),
        (100, "1%"),
        (9050, "91%"),
        (10000, "100%"),
    ] {
        let usage = DiskUsage { used, total: 10000 };
        let _ = app.update(Message::DiskUsageLoaded(
            app.disk_usage_generation,
            Some(usage),
        ));
        let (_, node, labels) = layout(&mut app.view(), &renderer, size);
        let copied = app
            .store_maintenance
            .disk_usage
            .perform(text_editor::Action::SelectAll)
            .unwrap();
        assert!(copied.starts_with(&format!("Занято на диске {expected}: ")));
        assert!(!labels.contains("%"));
        let help = labels.bounds(icon::glyph("help"));
        let cleanup = labels.bounds("Очистка");
        let mut nodes = vec![Layout::new(&node)];
        let (meter, bar) = loop {
            let current = nodes.pop().expect("disk usage progress bar");
            let bounds = current.bounds();
            if bounds.height == 8.0
                && bounds.y > help.y
                && bounds.y < cleanup.y
                && let Some(bar) = current.children().next()
            {
                break (bounds, bar.bounds());
            }
            nodes.extend(current.children());
        };
        assert_eq!(bar.height, 8.0);
        assert!((bar.center_x() - meter.center_x()).abs() < 1.0);
        assert_eq!(bar.x - meter.x, 8.0);
        assert_eq!(bar, *first_layout.get_or_insert(bar));
    }

    for usage in [Some(DiskUsage { used: 0, total: 0 }), None] {
        let _ = app.update(Message::DiskUsageLoaded(app.disk_usage_generation, usage));
        let label = app
            .store_maintenance
            .disk_usage
            .perform(text_editor::Action::SelectAll)
            .unwrap();
        assert!(!label.contains('%'));
        let available = app
            .store_maintenance
            .disk_available
            .as_mut()
            .and_then(|label| label.perform(text_editor::Action::SelectAll));
        assert_eq!(available.as_deref(), usage.map(|_| "Свободно: 0 МиБ"));
    }
}

#[tokio::test]
async fn disk_usage_refreshes_after_store_changes_and_ignores_older_reads() {
    let mut app = boot_with_cache(Ok(None));
    app.set_language(LanguagePreference::Russian);
    let renderer = headless().await;
    let size = Size::new(800.0, 540.0);
    assert_eq!(app.update(open()).units(), 1);
    let first = app.disk_usage_generation;
    let usage = DiskUsage {
        used: 512 << 20,
        total: 3 << 29,
    };
    let _ = app.update(Message::DiskUsageLoaded(first, Some(usage)));
    let labels = layout(&mut app.view(), &renderer, size).2;
    let help = labels.bounds(icon::glyph("help"));
    assert!(help.y < labels.bounds("Очистка").y);
    let used = labels
        .focusables
        .iter()
        .find(|bounds| {
            (bounds.center_y() - help.center_y()).abs() < 1.0 && bounds.x + bounds.width <= help.x
        })
        .expect("disk usage label");
    assert!(labels.focusables.iter().any(|bounds| {
        bounds.x == used.x
            && bounds.y >= used.y + used.height
            && bounds.y + bounds.height <= labels.bounds("Очистка").y
    }));
    assert_eq!(
        app.store_maintenance
            .disk_usage
            .perform(text_editor::Action::SelectAll)
            .as_deref(),
        Some("Занято на диске 33%: 512 МиБ / 1,5 ГиБ")
    );
    assert_eq!(
        app.store_maintenance
            .disk_available
            .as_mut()
            .unwrap()
            .perform(text_editor::Action::SelectAll)
            .as_deref(),
        Some("Свободно: 1 ГиБ")
    );

    for (operation, outcome, expected_tasks) in [
        (Operation::Estimate, Outcome::Estimated(0), 0),
        (Operation::Clean, Outcome::Interrupted, 1),
        (Operation::Optimise, Outcome::Failed, 1),
    ] {
        let _ = app.update(Message::StoreMaintenance(Action::Start(operation)));
        assert_eq!(
            app.update(Message::StoreMaintenanceFinished(operation, outcome))
                .units(),
            expected_tasks
        );
    }

    let _ = app.update(Message::DiskUsageLoaded(app.disk_usage_generation, None));
    let _ = app.update(Message::DiskUsageLoaded(first, Some(usage)));
    assert_eq!(
        app.store_maintenance
            .disk_usage
            .perform(text_editor::Action::SelectAll)
            .as_deref(),
        Some("Не удалось определить объём диска.")
    );
    assert!(app.store_maintenance.disk_available.is_none());
    assert!(!app.is_busy());
}

#[test]
fn operations_open_the_journal_and_collapse_it_only_on_success() {
    for (operation, outcome, remains_open) in [
        (Operation::Clean, Outcome::Freed("1 MiB".into()), false),
        (Operation::Clean, Outcome::Empty, false),
        (Operation::Estimate, Outcome::Estimated(7824), false),
        (Operation::Estimate, Outcome::Failed, true),
        (Operation::Clean, Outcome::Completed, false),
        (Operation::Clean, Outcome::Failed, true),
        (Operation::Clean, Outcome::Interrupted, true),
        (Operation::Optimise, Outcome::Freed("3 MiB".into()), false),
        (Operation::Optimise, Outcome::Completed, false),
        (Operation::Optimise, Outcome::Failed, true),
        (Operation::Optimise, Outcome::Interrupted, true),
    ] {
        let mut app = boot_with_cache(Ok(None));
        let _ = app.update(open());
        assert!(!app.overview.journal_expanded);
        let _ = app.update(Message::StoreMaintenance(Action::Start(operation)));
        assert!(app.overview.journal_expanded);
        let _ = app.update(Message::StoreMaintenance(Action::Close));
        let _ = app.update(Message::StoreMaintenanceFinished(operation, outcome));
        assert_eq!(app.overview.journal_expanded, remains_open);
    }
}

#[tokio::test]
async fn compact_dialog_scrolls_to_the_optimise_button() {
    let mut app = boot_with_cache(Ok(None));
    app.set_language(LanguagePreference::Russian);
    assert_eq!(app.update(open()).units(), 1);
    let renderer = headless().await;
    let size = Size::new(560.0 / 1.5, 420.0 / 1.5);
    let mut view = app.view();
    let (mut tree, node, labels) = layout(&mut view, &renderer, size);
    let title = labels.bounds("Управление хранилищем");
    let close = labels.bounds(icon::glyph("close"));
    assert!(close.x >= title.x + title.width);
    assert!(labels.contains("/nix/store") && labels.contains("Истории сборок"));
    let description = labels.bounds(&app.i18n.text("store-optimise-description"));
    let hint = labels.bounds(&app.i18n.text("store-optimise-hint"));
    assert!(hint.y >= description.y + description.height);
    let clean = labels.bounds("Очистить");
    let optimise = labels.bounds("Оптимизировать");
    assert!(clean.y < labels.bounds("Оптимизация").y && clean.y > close.y);
    let cancel_buttons: Vec<_> = labels
        .text
        .iter()
        .filter(|(label, _)| label == "Отменить")
        .collect();
    assert_eq!(cancel_buttons.len(), 2);
    let estimate = labels.bounds("Оценить");
    assert_eq!(estimate.y, clean.y);
    assert!(estimate.x + estimate.width < cancel_buttons[0].1.x);

    for ((_, cancel), start) in cancel_buttons.into_iter().zip([clean, optimise]) {
        assert_eq!(cancel.y, start.y);
        assert!(cancel.x + cancel.width <= start.x);
    }

    let (viewport, _) = labels.scroll_viewport.unwrap();
    let bounds = Rectangle::with_size(size);
    let mut messages = Vec::new();
    view.as_widget_mut().update(
        &mut tree,
        &Event::Mouse(mouse::Event::WheelScrolled {
            delta: mouse::ScrollDelta::Pixels {
                x: 0.0,
                y: -optimise.y,
            },
        }),
        Layout::new(&node),
        mouse::Cursor::Available(viewport.center()),
        &renderer,
        &mut clipboard::Null,
        &mut Shell::new(&mut messages),
        &bounds,
    );
    let mut scrolled = Labels::default();
    view.as_widget_mut()
        .operate(&mut tree, Layout::new(&node), &renderer, &mut scrolled);
    let (_, translation) = scrolled.scroll_viewport.unwrap();
    let position = optimise.center() - translation;
    assert!(translation.y > 0.0 && viewport.contains(position));
    for event in [
        mouse::Event::ButtonPressed(mouse::Button::Left),
        mouse::Event::ButtonReleased(mouse::Button::Left),
    ] {
        view.as_widget_mut().update(
            &mut tree,
            &Event::Mouse(event),
            Layout::new(&node),
            mouse::Cursor::Available(position),
            &renderer,
            &mut clipboard::Null,
            &mut Shell::new(&mut messages),
            &bounds,
        );
    }
    assert!(matches!(
        messages.as_slice(),
        [Message::StoreMaintenance(Action::Start(
            Operation::Optimise
        ))]
    ));
}

#[tokio::test]
async fn both_operations_remain_exclusive_in_the_background_and_keep_separate_results() {
    let mut app = boot_with_cache(Ok(None));
    app.config = Some(Config {
        repository: "https://github.com/example/config".into(),
        ..Config::default()
    });
    app.git_available = true;
    let renderer = headless().await;
    let size = Size::new(800.0, 540.0);
    let _ = app.update(open());
    for (operation, other, running, notice) in [
        (
            Operation::Clean,
            Operation::Optimise,
            "Cleaning the store",
            "Cleaning the Nix store…",
        ),
        (
            Operation::Optimise,
            Operation::Clean,
            "Optimizing the store",
            "Optimizing the Nix store…",
        ),
    ] {
        let task = app.update(Message::StoreMaintenance(Action::Start(operation)));
        assert_eq!(task.units(), 1);
        for blocked in [operation, other] {
            assert_eq!(
                app.update(Message::StoreMaintenance(Action::Start(blocked)))
                    .units(),
                0
            );
        }
        let _ = app.update(Message::StoreMaintenance(Action::Cancel(other)));
        let _ = app.update(Message::StoreMaintenanceFinished(other, Outcome::Failed));
        let _ = app.update(Message::StoreMaintenance(Action::Close));
        let labels = layout(&mut app.view(), &renderer, size).2;
        let notice_bounds = labels.bounds(notice);
        assert!((0.0..32.0).contains(&notice_bounds.x));
        assert!(notice_bounds.y + notice_bounds.height > size.height - 32.0);
        for action in [
            Message::OpenSettingsMenu,
            Message::OpenCacheSettings,
            Message::OpenSettings,
            Message::OpenRepositorySettings,
            Message::Overview(overview::Message::OpenBuildHistory),
            Message::Overview(overview::Message::Download),
            Message::Overview(overview::Message::Rebuild),
        ] {
            assert_eq!(app.update(action).units(), 0);
            assert!(matches!(app.screen, Screen::Overview));
            assert!(!app.settings_menu_open);
        }
        let _ = app.update(Message::Overview(overview::Message::OpenActionsMenu));
        assert!(app.overview.actions_menu_open);
        let _ = app.update(open());
        let labels = layout(&mut app.view(), &renderer, size).2;
        assert!(labels.contains(running));
        assert_eq!(
            labels.text.last(),
            Some(&(notice.to_owned(), notice_bounds))
        );
        if operation == Operation::Optimise {
            assert!(labels.contains("Cleanup interrupted"));
        }
        let _ = app.update(Message::StoreMaintenance(Action::Cancel(operation)));
        assert!(matches!(
            app.store_maintenance.active,
            Some(Run {
                cancellation: Cancellation::Requested,
                ..
            })
        ));
        let _ = app.update(Message::DismissDialog);
        assert!(app.is_busy());
        let _ = app.update(Message::StoreMaintenanceFinished(
            operation,
            Outcome::Interrupted,
        ));
        assert!(!app.is_busy());
        assert!(!layout(&mut app.view(), &renderer, size).2.contains(notice));
        let _ = app.update(open());
    }
    let labels = layout(&mut app.view(), &renderer, size).2;
    assert!(labels.contains("Cleanup interrupted") && labels.contains("Optimization interrupted"));
}

#[test]
fn application_exit_waits_for_either_operation_and_allows_interrupt_retry() {
    for operation in [Operation::Clean, Operation::Optimise, Operation::Estimate] {
        let mut app = boot_with_cache(Ok(None));
        let (interrupt, mut requests) = tokio::sync::mpsc::channel(1);
        app.store_maintenance.active = Some(Run {
            operation,
            interrupt,
            cancellation: Cancellation::Available,
        });
        let id = window::Id::unique();
        assert_eq!(app.update(Message::WindowCloseRequested(id)).units(), 0);
        assert_eq!(app.pending_close, Some(id));
        requests.try_recv().expect("first interrupt request");
        let _ = app.update(Message::StoreMaintenanceInterruptFailed(operation));
        assert!(app.pending_close.is_none());
        assert!(matches!(
            app.store_maintenance.active,
            Some(Run {
                cancellation: Cancellation::Failed,
                ..
            })
        ));
        assert_eq!(app.update(Message::WindowCloseRequested(id)).units(), 0);
        requests.try_recv().expect("retried interrupt request");
        assert_eq!(
            app.update(Message::StoreMaintenanceFinished(
                operation,
                Outcome::Interrupted
            ))
            .units(),
            1
        );
        assert!(app.pending_close.is_none());
    }
}

#[tokio::test]
async fn journal_interrupts_each_store_operation_and_allows_retry() {
    let renderer = headless().await;
    let size = Size::new(800.0, 540.0);
    for operation in [Operation::Clean, Operation::Estimate, Operation::Optimise] {
        let mut app = boot_with_cache(Ok(None));
        let _ = app.update(open());
        let _ = app.update(Message::StoreMaintenance(Action::Start(operation)));
        let (interrupt, mut requests) = tokio::sync::mpsc::channel(1);
        app.store_maintenance
            .active_run(operation)
            .unwrap()
            .interrupt = interrupt;
        let _ = app.update(Message::StoreMaintenance(Action::Close));

        for enabled in [true, false, true] {
            let mut messages = Vec::new();
            let mut view = app.view();
            let (mut tree, node, labels) = layout(&mut view, &renderer, size);
            let stop = labels.bounds(icon::glyph("stop")).center();
            for event in [
                mouse::Event::ButtonPressed(mouse::Button::Left),
                mouse::Event::ButtonReleased(mouse::Button::Left),
            ] {
                view.as_widget_mut().update(
                    &mut tree,
                    &Event::Mouse(event),
                    Layout::new(&node),
                    mouse::Cursor::Available(stop),
                    &renderer,
                    &mut clipboard::Null,
                    &mut Shell::new(&mut messages),
                    &Rectangle::with_size(size),
                );
            }
            drop(view);
            if enabled {
                assert!(
                    matches!(messages.as_slice(), [Message::Overview(overview::Message::InterruptStore(op))] if *op == operation)
                );
                let _ = app.update(messages.pop().unwrap());
                requests.try_recv().expect("journal interrupt request");
            } else {
                assert!(messages.is_empty());
                let _ = app.update(Message::StoreMaintenanceInterruptFailed(operation));
            }
        }
        let _ = app.update(Message::StoreMaintenanceFinished(
            operation,
            Outcome::Interrupted,
        ));
        assert!(
            !layout(&mut app.view(), &renderer, size)
                .2
                .contains(icon::glyph("stop"))
        );
    }
}

#[tokio::test]
async fn estimate_uses_the_cleanup_controls_and_shows_its_explanation() {
    let mut app = boot_with_cache(Ok(None));
    app.set_language(LanguagePreference::Russian);
    let renderer = headless().await;
    let size = Size::new(800.0, 540.0);
    let _ = app.update(open());
    let task = app.update(Message::StoreMaintenance(Action::Start(
        Operation::Estimate,
    )));
    assert_eq!(task.units(), 1);
    assert_eq!(
        app.update(Message::StoreMaintenance(Action::Start(Operation::Clean)))
            .units(),
        0
    );
    let notice = "Оценка эффективности очистки…";
    let labels = layout(&mut app.view(), &renderer, size).2;
    let mut matching = labels.text.iter().filter(|(label, _)| label == notice);
    let (_, status_bounds) = matching.next().expect("estimate status in dialog");
    let (_, notice_bounds) = matching.next().expect("estimate notification");
    assert_ne!(status_bounds, notice_bounds);
    let _ = app.update(Message::StoreMaintenance(Action::Cancel(
        Operation::Estimate,
    )));
    assert!(
        layout(&mut app.view(), &renderer, size)
            .2
            .contains("Прерывание оценки")
    );
    let _ = app.update(Message::StoreMaintenanceFinished(
        Operation::Estimate,
        Outcome::Interrupted,
    ));
    assert!(!layout(&mut app.view(), &renderer, size).2.contains(notice));

    let _ = app.update(Message::StoreMaintenance(Action::Start(
        Operation::Estimate,
    )));
    let _ = app.update(Message::StoreMaintenance(Action::Close));
    assert_eq!(
        layout(&mut app.view(), &renderer, size).2.bounds(notice),
        *notice_bounds
    );
    let _ = app.update(Message::StoreMaintenanceFinished(
        Operation::Estimate,
        Outcome::Estimated(3 << 29),
    ));
    let _ = app.update(open());
    let labels = layout(&mut app.view(), &renderer, size).2;
    assert!(!labels.contains(notice));
    let (result, bounds) = labels
        .text
        .iter()
        .find(|(s, _)| s.starts_with("Будет удалено: примерно"))
        .unwrap();
    assert_eq!(
        result.replace(['\u{2068}', '\u{2069}'], ""),
        "Будет удалено: примерно 1,5 ГиБ"
    );
    assert!(labels.text.iter().any(|(label, help)| {
        label == icon::glyph("help")
            && help.x >= bounds.x + bounds.width
            && bounds.y <= help.center_y()
            && help.center_y() <= bounds.y + bounds.height
    }));

    for (bytes, expected) in [
        (0, "0 МиБ"),
        (1 << 19, "0,5 МиБ"),
        (1 << 20, "1 МиБ"),
        (1023 << 20, "1023 МиБ"),
        (1 << 30, "1 ГиБ"),
    ] {
        let _ = app.update(Message::StoreMaintenance(Action::Start(
            Operation::Estimate,
        )));
        let _ = app.update(Message::StoreMaintenanceFinished(
            Operation::Estimate,
            Outcome::Estimated(bytes),
        ));
        let labels = layout(&mut app.view(), &renderer, size).2;
        assert!(labels.text.iter().any(|(label, _)| {
            label.replace(['\u{2068}', '\u{2069}'], "")
                == format!("Будет удалено: примерно {expected}")
        }));
    }
}
