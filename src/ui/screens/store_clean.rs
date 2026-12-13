use fluent_bundle::FluentArgs;
use iced::{
    Center, Element, Fill, Shrink,
    widget::{
        button, column, container, progress_bar, row, rule, scrollable, space, text, text_editor,
        tooltip,
    },
};
use tokio::sync::mpsc;

use crate::{
    i18n::I18n,
    store_clean::{DiskUsage, Operation, Outcome},
    ui::{
        components::{icon_button, popup, selectable_text},
        modal,
        style::{self, TOOLTIP_TEXT_SIZE, buttons, colors, containers, spacing},
    },
};

#[derive(Clone)]
pub enum Message {
    Close,
    Start(Operation),
    Cancel(Operation),
    SelectDiskUsage(text_editor::Action),
    SelectDiskAvailable(text_editor::Action),
}

pub struct State {
    pub active: Option<Run>,
    pub disk_usage: selectable_text::Label,
    pub disk_available: Option<selectable_text::Label>,
    disk_percent: Option<f64>,
    cleanup_result: Option<(Operation, Outcome)>,
    optimisation_result: Option<Outcome>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            active: None,
            disk_usage: selectable_text::Label::new(16),
            disk_available: None,
            disk_percent: None,
            cleanup_result: None,
            optimisation_result: None,
        }
    }
}

pub struct Run {
    pub operation: Operation,
    pub interrupt: mpsc::Sender<()>,
    pub cancellation: Cancellation,
}

#[derive(PartialEq, Eq)]
pub enum Cancellation {
    Available,
    Requested,
    Failed,
}

impl Run {
    pub fn interrupt(&mut self) {
        if self.cancellation != Cancellation::Requested && self.interrupt.try_send(()).is_ok() {
            self.cancellation = Cancellation::Requested;
        }
    }
}

impl State {
    pub fn running(&self) -> bool {
        self.active.is_some()
    }

    pub fn active_run(&mut self, operation: Operation) -> Option<&mut Run> {
        self.active
            .as_mut()
            .filter(|run| run.operation == operation)
    }

    pub fn finish(&mut self, operation: Operation, outcome: Outcome) {
        self.active = None;
        match operation {
            Operation::Clean | Operation::Estimate => {
                self.cleanup_result = Some((operation, outcome))
            }
            Operation::Optimise => self.optimisation_result = Some(outcome),
        }
    }

    pub fn view<'a>(&'a self, i18n: &'a I18n) -> Element<'a, Message> {
        modal::dialog(
            move || {
                let header = row![
                    text(i18n.text("store-maintenance-title")).size(22),
                    space().width(Fill),
                    icon_button::close(i18n.text("app-close"), Some(Message::Close))
                ]
                .align_y(Center)
                .spacing(spacing::LG);
                let body = column![
                    self.disk_usage_view(i18n),
                    self.section(i18n, Operation::Clean),
                    rule::horizontal(1),
                    self.section(i18n, Operation::Optimise),
                ]
                .spacing(spacing::XL);
                column![header, scrollable(body).height(Shrink).spacing(spacing::MD)]
                    .spacing(spacing::LG)
                    .into()
            },
            Some(Message::Close),
        )
    }

    fn disk_usage_view<'a>(&'a self, i18n: &I18n) -> Element<'a, Message> {
        let label = row![
            self.disk_usage.view(colors::TEXT, Message::SelectDiskUsage),
            popup::help(i18n.text("store-disk-help")),
        ]
        .align_y(Center)
        .spacing(spacing::SM);
        let available = self
            .disk_available
            .as_ref()
            .map(|label| label.view(colors::TEXT, Message::SelectDiskAvailable));
        let meter = self.disk_percent.map(|percent| {
            container(
                progress_bar(0.0..=100.0, percent as f32)
                    .girth(8)
                    .style(style::disk_usage_bar),
            )
            .padding([0.0, spacing::MD])
        });
        column![column![label, available].spacing(spacing::SM), meter]
            .spacing(spacing::XL)
            .into()
    }

    pub fn disk_usage_loading(&mut self, i18n: &I18n) {
        self.disk_percent = None;
        self.disk_usage.set_text(&i18n.text("store-disk-loading"));
        self.set_disk_available(&i18n.text("store-disk-available-loading"));
    }

    fn set_disk_available(&mut self, text: &str) {
        self.disk_available
            .get_or_insert_with(|| selectable_text::Label::new(16))
            .set_text(text);
    }

    pub fn disk_usage_loaded(&mut self, i18n: &I18n, usage: Option<DiskUsage>) {
        self.disk_percent = usage
            .filter(|u| u.total > 0)
            .map(|u| 100.0 * u.used as f64 / u.total as f64);
        let label = match usage {
            Some(usage) => {
                let mut args = FluentArgs::new();
                args.set("used", format_size(i18n, usage.used));
                args.set("total", format_size(i18n, usage.total));
                args.set("available", format_size(i18n, usage.total - usage.used));
                let key = if let Some(percent) = self.disk_percent {
                    let rounded = if percent < 0.1 {
                        0.0
                    } else if percent < 1.0 {
                        (percent * 10.0).round() / 10.0
                    } else {
                        percent.round()
                    };
                    args.set("percent", i18n.decimal(rounded));
                    "store-disk-usage-percent"
                } else {
                    "store-disk-usage"
                };
                // omit Fluent's invisible isolation marks from the clipboard text
                let label = |key| {
                    i18n.with_args(key, &args)
                        .replace(['\u{2068}', '\u{2069}'], "")
                };
                self.set_disk_available(&label("store-disk-available"));
                label(key)
            }
            None => {
                self.disk_available = None;
                i18n.text("store-disk-unavailable")
            }
        };
        self.disk_usage.set_text(&label);
    }

    fn section<'a>(&self, i18n: &I18n, operation: Operation) -> Element<'a, Message> {
        let label = |suffix| i18n.text(&key(operation, suffix));
        let active = self.active.as_ref().filter(|run| {
            run.operation == operation
                || (operation == Operation::Clean && run.operation == Operation::Estimate)
        });
        let section = column![
            text(label("title")).size(18),
            text(label("description")),
            text(label("hint")).size(14).color(colors::TEXT_MUTED),
        ]
        .spacing(spacing::MD);

        let result = match operation {
            Operation::Clean | Operation::Estimate => self
                .cleanup_result
                .as_ref()
                .map(|(op, outcome)| (*op, outcome)),
            Operation::Optimise => self
                .optimisation_result
                .as_ref()
                .map(|outcome| (operation, outcome)),
        };
        let status: Option<Element<'a, Message>> = match active {
            Some(run) => {
                let (suffix, color) = match run.cancellation {
                    Cancellation::Available => ("running", colors::INFO),
                    Cancellation::Requested => ("interrupting", colors::INFO),
                    Cancellation::Failed => ("interrupt-failed", colors::DANGER),
                };
                Some(
                    text(i18n.text(&key(run.operation, suffix)))
                        .color(color)
                        .into(),
                )
            }
            None => result.map(|(op, outcome)| result_view(i18n, op, outcome)),
        };
        let cancel = active
            .filter(|run| run.cancellation != Cancellation::Requested)
            .map(|run| Message::Cancel(run.operation));
        let estimate = (operation == Operation::Clean).then(|| {
            tooltip(
                button(text(i18n.text("store-estimate-start")))
                    .style(buttons::secondary)
                    .padding([7, 12])
                    .on_press_maybe(
                        (!self.running()).then_some(Message::Start(Operation::Estimate)),
                    ),
                text(i18n.text("store-estimate-tooltip")).size(TOOLTIP_TEXT_SIZE),
                tooltip::Position::Top,
            )
            .gap(spacing::SM)
            .style(containers::card)
        });
        let actions = row![
            estimate,
            space().width(Fill),
            button(text(i18n.text("store-maintenance-cancel")))
                .style(buttons::secondary)
                .padding([7, 12])
                .on_press_maybe(cancel),
            button(text(label("start")))
                .style(buttons::primary)
                .padding([7, 12])
                .on_press_maybe((!self.running()).then_some(Message::Start(operation))),
        ]
        .spacing(spacing::MD);
        section.push(status).push(actions).into()
    }
}

fn format_size(i18n: &I18n, bytes: u64) -> String {
    const MIB: u64 = 1 << 20;
    const GIB: u64 = 1 << 30;
    let (divisor, unit) = if bytes < GIB {
        (MIB, "mib")
    } else {
        (GIB, "gib")
    };
    let mut args = FluentArgs::new();
    args.set("amount", i18n.decimal(bytes as f64 / divisor as f64));
    args.set("unit", unit);
    i18n.with_args("store-size", &args)
}

fn result_view<'a>(i18n: &I18n, operation: Operation, outcome: &Outcome) -> Element<'a, Message> {
    let (label, color) = match outcome {
        Outcome::Estimated(bytes) => {
            let mut args = FluentArgs::new();
            args.set("size", format_size(i18n, *bytes));
            return row![
                text(i18n.with_args("store-estimate-result", &args)).color(colors::PURPLE),
                popup::help(i18n.text("store-estimate-help")),
            ]
            .align_y(Center)
            .spacing(spacing::SM)
            .into();
        }
        Outcome::Freed(amount) => {
            let mut args = FluentArgs::new();
            args.set("amount", amount.as_str());
            (
                i18n.with_args(&key(operation, "freed"), &args),
                colors::SUCCESS,
            )
        }
        Outcome::Empty => (i18n.text("store-clean-empty"), colors::SUCCESS),
        Outcome::Completed => (i18n.text(&key(operation, "completed")), colors::SUCCESS),
        Outcome::Interrupted => (i18n.text(&key(operation, "interrupted")), colors::WARNING),
        Outcome::Failed => (i18n.text(&key(operation, "failed")), colors::DANGER),
    };
    text(label).color(color).into()
}

fn key(operation: Operation, suffix: &str) -> String {
    let prefix = match operation {
        Operation::Estimate => "store-estimate",
        Operation::Clean => "store-clean",
        Operation::Optimise => "store-optimise",
    };
    format!("{prefix}-{suffix}")
}
