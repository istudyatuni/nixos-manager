use iced::{Size, window};

use super::support::{boot_with_cache, headless, layout};
use crate::{
    app::Message,
    config::Config,
    i18n::LanguagePreference,
    store_clean::Outcome,
    ui::{
        icon,
        screens::{
            Screen, overview,
            store_clean::{Cancellation, Message as Action, State},
        },
    },
};

fn open() -> Message {
    Message::Overview(overview::Message::OpenStoreClean)
}

#[test]
fn cleanup_opens_the_journal_and_collapses_it_only_on_success() {
    for (outcome, remains_open) in [
        (Outcome::Freed("1 MiB".into()), false),
        (Outcome::Empty, false),
        (Outcome::Completed, false),
        (Outcome::Failed, true),
        (Outcome::Interrupted, true),
    ] {
        let mut app = boot_with_cache(Ok(None));
        let _ = app.update(open());
        assert!(!app.overview.journal_expanded);
        let _ = app.update(Message::StoreClean(Action::Clean));
        assert!(app.overview.journal_expanded);
        let _ = app.update(Message::StoreClean(Action::Close));
        let _ = app.update(Message::StoreCleanFinished(outcome));
        assert_eq!(app.overview.journal_expanded, remains_open);
    }
}

#[tokio::test]
async fn closing_and_reopening_cleanup_preserves_the_run_and_its_result() {
    let mut app = boot_with_cache(Ok(None));
    app.config = Some(Config {
        repository: "https://github.com/example/config".into(),
        ..Config::default()
    });
    app.git_available = true;
    app.set_language(LanguagePreference::Russian);
    assert_eq!(app.update(open()).units(), 0);
    let renderer = headless().await;
    let size = Size::new(560.0 / 1.5, 420.0 / 1.5);
    let labels = layout(&mut app.view(), &renderer, size).2;
    let title = labels.bounds("Очистка хранилища");
    let close = labels.bounds(icon::glyph("close"));
    assert!(close.x >= title.x + title.width);
    assert!(labels.contains("/nix/store") && labels.contains("Истории сборок"));
    let cancel = labels.bounds("Отменить");
    let clean = labels.bounds("Очистить");
    assert!(cancel.x + cancel.width <= clean.x);
    assert!(cancel.y > close.y && clean.y + clean.height <= size.height);
    let task = app.update(Message::StoreClean(Action::Clean));
    assert_eq!(task.units(), 1);
    assert_eq!(app.update(Message::StoreClean(Action::Clean)).units(), 0);
    let _ = app.update(Message::StoreClean(Action::Close));
    for action in [
        Message::OpenSettingsMenu,
        Message::OpenCacheSettings,
        Message::OpenSettings,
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
    assert!(
        layout(&mut app.view(), &renderer, size)
            .2
            .contains("Идёт очистка")
    );
    let _ = app.update(Message::StoreClean(Action::Cancel));
    assert!(matches!(
        app.store_clean,
        State::Running {
            cancellation: Cancellation::Requested,
            ..
        }
    ));
    let _ = app.update(Message::DismissDialog);
    assert!(app.is_busy());
    let _ = app.update(Message::StoreCleanFinished(Outcome::Interrupted));
    assert!(!app.is_busy());
    let _ = app.update(open());
    assert!(
        layout(&mut app.view(), &renderer, size)
            .2
            .contains("Очистка прервана")
    );
    assert_eq!(app.update(Message::StoreClean(Action::Clean)).units(), 1);
}

#[test]
fn closing_the_application_waits_for_cleanup_and_allows_retry_if_signalling_fails() {
    let mut app = boot_with_cache(Ok(None));
    let (interrupt, mut requests) = tokio::sync::mpsc::channel(1);
    app.store_clean = State::Running {
        interrupt,
        cancellation: Cancellation::Available,
    };
    let id = window::Id::unique();
    assert_eq!(app.update(Message::WindowCloseRequested(id)).units(), 0);
    assert!(matches!(
        app.store_clean,
        State::Running {
            cancellation: Cancellation::Requested,
            ..
        }
    ));
    assert_eq!(app.pending_close, Some(id));
    requests.try_recv().expect("first interrupt request");
    let _ = app.update(Message::StoreCleanInterruptFailed);
    assert!(app.pending_close.is_none());
    assert!(matches!(
        app.store_clean,
        State::Running {
            cancellation: Cancellation::Failed,
            ..
        }
    ));
    assert_eq!(app.update(Message::WindowCloseRequested(id)).units(), 0);
    assert_eq!(app.pending_close, Some(id));
    assert_eq!(
        app.update(Message::StoreCleanFinished(Outcome::Interrupted))
            .units(),
        1
    );
    assert!(app.pending_close.is_none());
    requests.try_recv().expect("retried interrupt request");
}
