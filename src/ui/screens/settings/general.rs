use std::{
    fmt,
    num::{NonZeroU32, NonZeroUsize},
};

use fluent_bundle::FluentArgs;
use iced::{
    Center, Element, Fill, Padding,
    alignment::Horizontal,
    widget::{
        Column, Row, button, column, container, pick_list, row, scrollable, space, stack, text,
    },
};

use crate::{
    config::{LogRetention, MIN_LOG_LINE_LIMIT, NotificationThreshold, UI_SCALES},
    i18n::{I18n, LanguagePreference},
    ui::{
        components::{icon, label_width, menu, popup, text_input::text_input},
        style::{buttons, colors, containers, pick_lists, spacing},
    },
};

use super::{DurationField, LogKind, Message, State};

const FIELD_WIDTH: f32 = 176.0;
const ARROW_WIDTH: f32 = 34.0;

impl State {
    pub(super) fn general_inputs_invalid(&self) -> bool {
        self.log_line_limit_invalid()
            || self.log_retention_invalid()
            || self.notification_minutes_invalid()
    }

    fn log_line_limit_invalid(&self) -> bool {
        parse_log_line_limit(&self.log_line_limit_input).is_none()
    }

    pub(super) fn log_retention(&self, kind: LogKind) -> (LogRetention, &str) {
        match kind {
            LogKind::Regular => (self.draft.log_retention, &self.log_retention_days_input),
            LogKind::Empty => (
                self.draft.empty_log_retention,
                &self.empty_log_retention_days_input,
            ),
        }
    }

    fn log_retention_mut(&mut self, kind: LogKind) -> (&mut LogRetention, &mut String) {
        match kind {
            LogKind::Regular => (
                &mut self.draft.log_retention,
                &mut self.log_retention_days_input,
            ),
            LogKind::Empty => (
                &mut self.draft.empty_log_retention,
                &mut self.empty_log_retention_days_input,
            ),
        }
    }

    fn log_retention_invalid(&self) -> bool {
        [LogKind::Regular, LogKind::Empty].into_iter().any(|kind| {
            let (retention, input) = self.log_retention(kind);
            matches!(retention, LogRetention::Custom(_)) && input.parse::<NonZeroU32>().is_err()
        })
    }

    fn notification_minutes(&self) -> Option<NonZeroU32> {
        self.notification_minutes_input.parse().ok()
    }

    pub(super) fn notification_minutes_invalid(&self) -> bool {
        matches!(
            self.draft.notification_threshold,
            NotificationThreshold::Custom(_)
        ) && self.notification_minutes().is_none()
    }

    pub(super) fn change_log_line_limit(&mut self, value: String) {
        if let Some(limit) = parse_log_line_limit(&value) {
            self.draft.log_line_limit = limit;
        }
        self.log_line_limit_input = value;
    }

    pub(super) fn change_log_retention(&mut self, kind: LogKind, retention: LogRetention) {
        self.duration_menu = None;
        *self.log_retention_mut(kind).0 = retention;
    }

    pub(super) fn change_log_retention_days(&mut self, kind: LogKind, value: String) {
        let (retention, input) = self.log_retention_mut(kind);
        if let Ok(days) = value.parse() {
            *retention = LogRetention::Custom(days);
        }
        *input = value;
    }

    pub(super) fn change_notification_minutes(&mut self, value: String) {
        self.notification_minutes_input = value;
        if let Some(minutes) = self.notification_minutes() {
            self.draft.notification_threshold = NotificationThreshold::Custom(minutes);
        }
    }

    pub(super) fn edit_custom_duration(&mut self, field: DurationField) {
        self.duration_menu = None;
        match field {
            DurationField::Retention(kind) => {
                let (retention, input) = self.log_retention_mut(kind);
                if !matches!(retention, LogRetention::Custom(_)) {
                    let days = custom_retention_days(*retention);
                    *retention = LogRetention::Custom(days);
                    *input = days.to_string();
                }
            }
            DurationField::Notifications => {
                let threshold = &mut self.draft.notification_threshold;
                if !matches!(threshold, NotificationThreshold::Custom(_)) {
                    let minutes = threshold.minutes().unwrap_or(NonZeroU32::MIN);
                    *threshold = NotificationThreshold::Custom(minutes);
                    self.notification_minutes_input = minutes.to_string();
                }
            }
        }
    }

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
            .width(FIELD_WIDTH)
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
        let preset = (!matches!(selected, Custom(_))).then_some(selected);
        let invalid = preset.is_none() && input.parse::<NonZeroU32>().is_err();
        let options = [
            (Some(Disabled), "settings-log-retention-disabled"),
            (Some(Day), "settings-log-retention-day"),
            (Some(Week), "settings-log-retention-week"),
            (Some(Month), "settings-log-retention-month"),
            (Some(Year), "settings-log-retention-year"),
            (Some(Forever), "settings-log-retention-forever"),
            (None, "settings-log-retention-custom"),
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
        let field = DurationField::Retention(kind);
        let control = self.duration_selector(
            options,
            preset,
            editing,
            preset.is_none().then(|| CustomDuration {
                field,
                input,
                unit: i18n.text("settings-log-retention-unit"),
                invalid,
                submit,
            }),
            move |value| match value {
                Some(retention) => Message::LogRetentionChanged(kind, retention),
                None => Message::EditCustomDuration(field),
            },
        );
        column![setting_row(i18n.text(label), control)]
            .push(matches!(kind, LogKind::Empty).then(|| {
                text(i18n.text("settings-empty-log-retention-hint"))
                    .size(13)
                    .color(colors::TEXT_MUTED)
                    .wrapping(text::Wrapping::WordOrGlyph)
            }))
            .push(invalid.then(|| {
                text(i18n.text("settings-log-retention-days-invalid"))
                    .size(13)
                    .color(colors::DANGER)
            }))
            .spacing(spacing::SM)
    }

    fn notifications<'a>(
        &'a self,
        i18n: &'a I18n,
        editing: bool,
        submit: Option<Message>,
    ) -> Column<'a, Message> {
        use NotificationThreshold::{
            Custom, Hour, Never, TenMinutes, ThirtyMinutes, TwentyMinutes,
        };

        let selected = self.draft.notification_threshold;
        let preset = (!matches!(selected, Custom(_))).then_some(selected);
        let options = [
            (Some(Never), "settings-notification-never"),
            (Some(TenMinutes), "settings-notification-ten-minutes"),
            (Some(TwentyMinutes), "settings-notification-twenty-minutes"),
            (Some(ThirtyMinutes), "settings-notification-thirty-minutes"),
            (Some(Hour), "settings-notification-hour"),
            (None, "settings-notification-custom"),
        ]
        .into_iter()
        .map(|(value, key)| SelectOption {
            value,
            label: i18n.text(key),
        })
        .collect();
        let invalid = self.notification_minutes_invalid();
        let field = DurationField::Notifications;
        let control = self.duration_selector(
            options,
            preset,
            editing,
            preset.is_none().then(|| CustomDuration {
                field,
                input: &self.notification_minutes_input,
                unit: i18n.text("settings-notification-unit"),
                invalid,
                submit,
            }),
            move |value| match value {
                Some(threshold) => Message::NotificationThresholdChanged(threshold),
                None => Message::EditCustomDuration(field),
            },
        );
        column![
            text(i18n.text("settings-notifications-section")).size(18),
            column![
                setting_row(i18n.text("settings-notification-threshold"), control),
                text(i18n.text("settings-notification-threshold-hint"))
                    .size(13)
                    .color(colors::TEXT_MUTED)
                    .wrapping(text::Wrapping::WordOrGlyph),
            ]
            .push(invalid.then(|| {
                text(i18n.text("settings-notification-minutes-invalid"))
                    .size(13)
                    .color(colors::DANGER)
            }))
            .spacing(spacing::SM),
        ]
        .spacing(spacing::LG)
    }

    fn duration_selector<'a, T: Clone + PartialEq + 'a>(
        &self,
        options: Vec<SelectOption<T>>,
        selected: T,
        editing: bool,
        custom: Option<CustomDuration<'a>>,
        on_select: impl Fn(T) -> Message + 'a,
    ) -> Element<'a, Message> {
        let Some(custom) = custom else {
            return selector(options, selected, editing, on_select);
        };
        let field = custom.field;
        let open = editing && self.duration_menu == Some(field);
        let unit_width = label_width(&custom.unit, 13.0.into());
        let input = text_input("", custom.input)
            .id(field.input_id())
            .width(FIELD_WIDTH)
            .padding(Padding {
                right: ARROW_WIDTH + unit_width + spacing::MD,
                ..[8.0, 10.0].into()
            })
            .digits_only()
            .invalid(custom.invalid)
            .on_input_maybe(editing.then_some(move |value| match field {
                DurationField::Retention(kind) => Message::LogRetentionDaysChanged(kind, value),
                DurationField::Notifications => Message::NotificationMinutesChanged(value),
            }))
            .on_submit_maybe(custom.submit.filter(|_| !open));
        let arrow = button(container(icon::chevron_down().size(14)).center(Fill))
            .width(ARROW_WIDTH)
            .height(Fill)
            .padding(0)
            .style(buttons::bare)
            .on_press_maybe(editing.then_some(Message::ToggleDurationMenu(field)));
        let suffix = container(
            row![text(custom.unit).size(13).color(colors::TEXT_MUTED), arrow].align_y(Center),
        )
        .align_right(Fill)
        .height(Fill);
        let panel = open.then(|| {
            let items = Column::with_children(options.into_iter().map(|option| {
                let active = option.value == selected;
                menu::item(
                    text(option.label).size(15),
                    Some(on_select(option.value)),
                    active,
                )
            }));
            container(scrollable(items).spacing(spacing::SM))
                .width(FIELD_WIDTH)
                .padding(spacing::SM)
                .style(containers::card)
                .into()
        });
        popup::on_click_below(
            stack![input, suffix],
            panel,
            Message::CloseDurationMenu,
            Horizontal::Right,
        )
    }
}

struct CustomDuration<'a> {
    field: DurationField,
    input: &'a str,
    unit: String,
    invalid: bool,
    submit: Option<Message>,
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

fn select_field<'a, T: Clone + PartialEq + 'a>(
    label: String,
    options: Vec<SelectOption<T>>,
    selected: T,
    editing: bool,
    on_select: impl Fn(T) -> Message + 'a,
) -> Row<'a, Message> {
    setting_row(label, selector(options, selected, editing, on_select))
}

fn selector<'a, T: Clone + PartialEq + 'a>(
    options: Vec<SelectOption<T>>,
    selected: T,
    editing: bool,
    on_select: impl Fn(T) -> Message + 'a,
) -> Element<'a, Message> {
    let selected = options
        .iter()
        .find(|option| option.value == selected)
        .cloned();

    if editing {
        pick_list(options, selected, move |option| on_select(option.value))
            .handle(icon::pick_list_handle())
            .width(FIELD_WIDTH)
            .text_size(15)
            .padding([8, 10])
            .style(pick_lists::field)
            .menu_style(pick_lists::menu)
            .into()
    } else {
        text_input("", selected.as_ref().map_or("", |option| &option.label))
            .width(FIELD_WIDTH)
            .into()
    }
}

fn setting_row(label: String, control: Element<'_, Message>) -> Row<'_, Message> {
    row![text(label).size(14), space().width(Fill), control,]
        .align_y(Center)
        .spacing(spacing::LG)
}

pub(super) fn custom_retention_days(retention: LogRetention) -> NonZeroU32 {
    retention
        .days()
        .or_else(|| LogRetention::Year.days())
        .and_then(NonZeroU32::new)
        .unwrap_or(NonZeroU32::MIN)
}

fn parse_log_line_limit(input: &str) -> Option<NonZeroUsize> {
    input
        .trim()
        .parse()
        .ok()
        .filter(|&limit| limit >= MIN_LOG_LINE_LIMIT)
}
