use super::*;

#[test]
fn log_line_limit_requires_a_changed_integer_at_or_above_the_minimum() {
    let mut state = State::new(Section::General, None, None, false);
    for value in ["10000", "0", "99", "100x", "", "-1"] {
        state.update(Message::LogLineLimitChanged(value.into()), true);
        assert!(matches!(state.update(Message::Save, true), Action::None));
    }

    state.update(Message::LogLineLimitChanged("100".into()), true);
    let Action::Save(config) = state.update(Message::Save, true) else {
        panic!("expected the new limit to be saved");
    };
    assert_eq!(config.log_line_limit.get(), 100);
}

#[test]
fn custom_log_retention_starts_from_the_preset_and_requires_positive_days() {
    for (kind, key, default, default_days) in [
        (LogKind::Regular, "log_retention", LogRetention::Month, "30"),
        (
            LogKind::Empty,
            "empty_log_retention",
            LogRetention::Day,
            "1",
        ),
    ] {
        let mut state = State::new(Section::General, None, None, false);
        assert_eq!(state.log_retention(kind).0, default);
        let edit = Message::EditCustomDuration(DurationField::Retention(kind));
        state.update(edit.clone(), true);
        assert_eq!(state.log_retention(kind).1, default_days);
        for (preset, days) in [
            (LogRetention::Disabled, "1"),
            (LogRetention::Week, "7"),
            (LogRetention::Year, "365"),
            (LogRetention::Month, "30"),
            (LogRetention::Forever, "365"),
        ] {
            state.update(Message::LogRetentionChanged(kind, preset), true);
            state.update(edit.clone(), true);
            assert_eq!(
                state.log_retention(kind),
                (LogRetention::Custom(days.parse().unwrap()), days)
            );
        }
        assert!(state.can_save(true));
        for value in ["", "0", "7x", "-1", "4294967296"] {
            state.update(Message::LogRetentionDaysChanged(kind, value.into()), true);
            assert!(!state.can_dismiss_from_backdrop());
            assert!(matches!(state.update(Message::Save, true), Action::None));
        }
        state.update(Message::LogRetentionDaysChanged(kind, "12".into()), true);
        let Action::Save(config) = state.update(Message::Save, true) else {
            panic!("expected custom retention to be saved");
        };
        assert_eq!(
            serde_json::to_value(&config).unwrap()[key],
            serde_json::json!({"custom": 12}),
        );
        let state = State::new(Section::General, Some(&config), None, false);
        assert_eq!(state.log_retention(kind).1, "12");
        assert!(!state.can_save(true));
    }
}

#[test]
fn custom_notification_threshold_starts_from_the_preset_and_saves_positive_values() {
    let mut state = State::new(Section::General, None, None, false);
    assert_eq!(
        state.draft.notification_threshold,
        NotificationThreshold::TenMinutes
    );
    let edit = Message::EditCustomDuration(DurationField::Notifications);
    state.update(edit.clone(), true);
    assert_eq!(state.notification_minutes_input, "10");
    for (preset, minutes) in [
        (NotificationThreshold::Never, "1"),
        (NotificationThreshold::TwentyMinutes, "20"),
        (NotificationThreshold::ThirtyMinutes, "30"),
        (NotificationThreshold::Hour, "60"),
    ] {
        state.update(Message::NotificationThresholdChanged(preset), true);
        state.update(edit.clone(), true);
        assert_eq!(state.notification_minutes_input, minutes);
        assert_eq!(
            state.draft.notification_threshold,
            NotificationThreshold::Custom(minutes.parse().unwrap())
        );
    }
    for value in ["", "0", "-1", "4294967296"] {
        state.update(Message::NotificationMinutesChanged(value.into()), true);
        assert!(state.notification_minutes_invalid());
        assert!(matches!(state.update(Message::Save, true), Action::None));
    }
    state.update(Message::NotificationMinutesChanged("25".into()), true);
    let Action::Save(config) = state.update(Message::Save, true) else {
        panic!("expected the custom threshold to be saved");
    };
    let saved = serde_json::to_value(config).unwrap();
    assert_eq!(
        saved["notification_threshold"],
        serde_json::json!({"custom": 25})
    );
    let config = serde_json::from_value(saved).unwrap();
    let reopened = State::new(Section::General, Some(&config), None, false);
    assert_eq!(reopened.notification_minutes_input, "25");
    assert!(!reopened.can_save(true));
}

#[test]
fn saving_a_new_repository_only_requests_head() {
    let mut state = State::new(Section::Repository, None, None, true);
    state.update(
        Message::RepositoryChanged("https://github.com/example/repo".into()),
        true,
    );
    assert!(matches!(
        state.update(Message::Save, true),
        Action::LookupBranches(Some(RemoteQuery::Head))
    ));
    let (_, handle) = iced::Task::<()>::none().abortable();
    state.remote_lookup_started(1, RemoteQuery::Head, handle);
    assert!(matches!(
        state
            .branch_lookup(Some(RemoteQuery::Branches))
            .unwrap()
            .remote,
        Some(RemoteQuery::Branches)
    ));
    let draft = state
        .remote_lookup_finished(
            1,
            Ok(RemoteRefs {
                branches: None,
                default_branch: Some("main".to_owned()),
            }),
            true,
        )
        .unwrap();
    assert_eq!(draft.branch, "main");
    let lookup = state.branch_lookup(Some(RemoteQuery::Branches)).unwrap();
    assert!(matches!(lookup.remote, Some(RemoteQuery::Branches)));
}

#[test]
fn editing_the_draft_cancels_a_pending_save_but_moving_focus_does_not() {
    for (message, should_save) in [
        (Message::InputFocused, true),
        (Message::BranchChanged("other".into()), false),
    ] {
        let mut state = State::new(Section::Repository, None, None, true);
        state.update(
            Message::RepositoryChanged("https://github.com/example/repo".into()),
            true,
        );
        assert!(matches!(
            state.update(Message::Save, true),
            Action::LookupBranches(Some(RemoteQuery::Head))
        ));
        let (_, handle) = iced::Task::<()>::none().abortable();
        state.remote_lookup_started(1, RemoteQuery::Head, handle);
        state.update(message, true);
        let saved = state.remote_lookup_finished(
            1,
            Ok(RemoteRefs {
                branches: None,
                default_branch: Some("main".to_owned()),
            }),
            true,
        );
        assert_eq!(saved.is_some(), should_save);
    }
}
