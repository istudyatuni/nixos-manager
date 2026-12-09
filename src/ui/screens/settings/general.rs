use std::{fmt, num::NonZeroU32};

use fluent_bundle::FluentArgs;
use iced::{
    Center, Element, Fill,
    widget::{Column, Row, column, pick_list, row, space, text},
};

use crate::{
    config::{LogRetention, MIN_LOG_LINE_LIMIT, NotificationThreshold, UI_SCALES},
    i18n::{I18n, LanguagePreference},
    ui::{
        components::{icon, text_input::text_input},
        style::{colors, pick_lists, spacing},
    },
};

use super::{
    DEFAULT_CUSTOM_LOG_RETENTION_DAYS, DEFAULT_CUSTOM_NOTIFICATION_MINUTES, LogKind, Message, State,
};

impl State {
    pub(super) fn general_form<'a>(
        &'a self,
        i18n: &'a I18n,
        editing: bool,
        submit: Option<Message>,
    ) -> Column<'a, Message> {
        let interface = column![
            text(i18n.text("settings-interface-section")).size(18),
            language_field(i18n, self.draft.language, editing),
            scale_field(i18n, self.draft.ui_scale, editing),
        ]
        .spacing(spacing::LG);
        let log_line_limit_invalid = self.log_line_limit_invalid();
        let log_line_limit = text_input("", &self.log_line_limit_input)
            .width(176)
            .digits_only()
            .invalid(log_line_limit_invalid)
            .on_input_maybe(editing.then_some(Message::LogLineLimitChanged))
            .on_submit_maybe(submit.clone());
        let logs = column![
            text(i18n.text("settings-logs-section")).size(18),
            row![
                text(i18n.text("settings-log-line-limit")).size(14),
                space().width(Fill),
                Element::from(log_line_limit),
            ]
            .align_y(Center)
            .spacing(spacing::LG),
        ]
        .push(log_line_limit_invalid.then(|| {
            let mut args = FluentArgs::new();
            args.set("min", MIN_LOG_LINE_LIMIT.get());
            text(i18n.with_args("settings-log-line-limit-invalid", &args))
                .size(13)
                .color(colors::DANGER)
        }))
        .push(self.retention_field(i18n, LogKind::Regular, editing, submit.clone()))
        .push(self.retention_field(i18n, LogKind::Empty, editing, submit.clone()))
        .spacing(spacing::LG);
        column![interface, logs, self.notifications(i18n, editing, submit)].spacing(spacing::XL)
    }

    fn retention_field<'a>(
        &'a self,
        i18n: &'a I18n,
        kind: LogKind,
        editing: bool,
        submit: Option<Message>,
    ) -> Column<'a, Message> {
        use LogRetention::{Custom, Day, Disabled, Forever, Month, Week, Year};

        let (selected, input) = self.log_retention(kind);
        let days = input.parse::<NonZeroU32>().ok();
        let custom = match selected {
            Custom(_) => selected,
            _ => Custom(days.unwrap_or(DEFAULT_CUSTOM_LOG_RETENTION_DAYS)),
        };
        let invalid = matches!(selected, Custom(_)) && days.is_none();
        let options = [
            (Disabled, "settings-log-retention-disabled"),
            (Day, "settings-log-retention-day"),
            (Week, "settings-log-retention-week"),
            (Month, "settings-log-retention-month"),
            (Year, "settings-log-retention-year"),
            (Forever, "settings-log-retention-forever"),
            (custom, "settings-log-retention-custom"),
        ]
        .into_iter()
        .map(|(value, key)| SelectOption {
            value,
            label: i18n.text(key),
        })
        .collect();
        let label = match kind {
            LogKind::Regular => "settings-log-retention",
            LogKind::Empty => "settings-empty-log-retention",
        };
        let selector = select_field(i18n.text(label), options, selected, editing, move |value| {
            Message::LogRetentionChanged(kind, value)
        });
        let field = column![selector]
            .push(matches!(kind, LogKind::Empty).then(|| {
                text(i18n.text("settings-empty-log-retention-hint"))
                    .size(13)
                    .color(colors::TEXT_MUTED)
                    .wrapping(text::Wrapping::WordOrGlyph)
            }))
            .spacing(spacing::SM);
        column![field]
            .push(matches!(selected, Custom(_)).then(|| {
                let days = text_input("", input)
                    .width(176)
                    .digits_only()
                    .invalid(invalid)
                    .on_input_maybe(
                        editing
                            .then_some(move |value| Message::LogRetentionDaysChanged(kind, value)),
                    )
                    .on_submit_maybe(submit);
                row![
                    text(i18n.text("settings-log-retention-days")).size(14),
                    space().width(Fill),
                    Element::from(days),
                ]
                .align_y(Center)
                .spacing(spacing::LG)
            }))
            .push(invalid.then(|| {
                text(i18n.text("settings-log-retention-days-invalid"))
                    .size(13)
                    .color(colors::DANGER)
            }))
            .spacing(spacing::LG)
    }

    fn notifications<'a>(
        &'a self,
        i18n: &'a I18n,
        editing: bool,
        submit: Option<Message>,
    ) -> Column<'a, Message> {
        let threshold = self.draft.notification_threshold;
        let custom = self
            .notification_minutes()
            .unwrap_or(DEFAULT_CUSTOM_NOTIFICATION_MINUTES);
        let invalid = self.notification_minutes_invalid();
        column![
            text(i18n.text("settings-notifications-section")).size(18),
            column![
                notification_field(i18n, threshold, custom, editing),
                text(i18n.text("settings-notification-threshold-hint"))
                    .size(13)
                    .color(colors::TEXT_MUTED)
                    .wrapping(text::Wrapping::WordOrGlyph),
            ]
            .spacing(spacing::SM),
        ]
        .push(
            matches!(threshold, NotificationThreshold::Custom(_)).then(|| {
                let minutes = text_input("", &self.notification_minutes_input)
                    .width(176)
                    .digits_only()
                    .invalid(invalid)
                    .on_input_maybe(editing.then_some(Message::NotificationMinutesChanged))
                    .on_submit_maybe(submit);
                row![
                    text(i18n.text("settings-notification-minutes")).size(14),
                    space().width(Fill),
                    minutes,
                ]
                .align_y(Center)
                .spacing(spacing::LG)
            }),
        )
        .push(invalid.then(|| {
            text(i18n.text("settings-notification-minutes-invalid"))
                .size(13)
                .color(colors::DANGER)
        }))
        .spacing(spacing::LG)
    }
}

#[derive(Clone, PartialEq)]
struct SelectOption<T> {
    value: T,
    label: String,
}

impl<T> fmt::Display for SelectOption<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.label)
    }
}

fn language_field(i18n: &I18n, selected: LanguagePreference, editing: bool) -> Row<'_, Message> {
    let options = [
        (LanguagePreference::System, "settings-language-system"),
        (LanguagePreference::English, "settings-language-english"),
        (LanguagePreference::Russian, "settings-language-russian"),
    ]
    .into_iter()
    .map(|(value, key)| SelectOption {
        value,
        label: i18n.text(key),
    })
    .collect();
    select_field(
        i18n.text("settings-language"),
        options,
        selected,
        editing,
        Message::LanguageChanged,
    )
}

fn scale_field(i18n: &I18n, selected: u16, editing: bool) -> Row<'_, Message> {
    let mut args = FluentArgs::new();
    let options = UI_SCALES
        .into_iter()
        .map(|value| {
            args.set("percent", value);
            SelectOption {
                value,
                label: i18n.with_args("settings-scale-percent", &args),
            }
        })
        .collect();
    select_field(
        i18n.text("settings-scale"),
        options,
        selected,
        editing,
        Message::ScaleChanged,
    )
}

fn notification_field(
    i18n: &I18n,
    selected: NotificationThreshold,
    custom_minutes: NonZeroU32,
    editing: bool,
) -> Row<'_, Message> {
    use NotificationThreshold::{Custom, Hour, Never, TenMinutes, ThirtyMinutes, TwentyMinutes};

    let custom = match selected {
        Custom(_) => selected,
        _ => Custom(custom_minutes),
    };
    let options = [
        (Never, "settings-notification-never"),
        (TenMinutes, "settings-notification-ten-minutes"),
        (TwentyMinutes, "settings-notification-twenty-minutes"),
        (ThirtyMinutes, "settings-notification-thirty-minutes"),
        (Hour, "settings-notification-hour"),
        (custom, "settings-notification-custom"),
    ]
    .into_iter()
    .map(|(value, key)| SelectOption {
        value,
        label: i18n.text(key),
    })
    .collect();
    select_field(
        i18n.text("settings-notification-threshold"),
        options,
        selected,
        editing,
        Message::NotificationThresholdChanged,
    )
}

fn select_field<'a, T: Clone + PartialEq + 'a>(
    label: String,
    options: Vec<SelectOption<T>>,
    selected: T,
    editing: bool,
    on_select: impl Fn(T) -> Message + 'a,
) -> Row<'a, Message> {
    let selected = options
        .iter()
        .find(|option| option.value == selected)
        .cloned();

    let width = 176;
    let control: Element<'_, Message> = if editing {
        pick_list(options, selected, move |option| on_select(option.value))
            .handle(icon::pick_list_handle())
            .width(width)
            .text_size(15)
            .padding([8, 10])
            .style(pick_lists::field)
            .menu_style(pick_lists::menu)
            .into()
    } else {
        text_input("", selected.as_ref().map_or("", |option| &option.label))
            .width(width)
            .into()
    };

    row![text(label).size(14), space().width(Fill), control,]
        .align_y(Center)
        .spacing(spacing::LG)
}
