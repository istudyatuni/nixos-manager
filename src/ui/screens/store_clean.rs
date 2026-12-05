use fluent_bundle::FluentArgs;
use iced::{
    Center, Element, Fill, Shrink,
    widget::{button, column, row, rule, scrollable, space, text},
};
use tokio::sync::mpsc;

use crate::{
    i18n::I18n,
    store_clean::{Operation, Outcome},
    ui::{
        components::icon_button,
        modal,
        style::{buttons, colors, spacing},
    },
};

#[derive(Clone)]
pub enum Message {
    Close,
    Start(Operation),
    Cancel(Operation),
}

#[derive(Default)]
pub struct State {
    pub active: Option<Run>,
    cleanup_result: Option<Outcome>,
    optimisation_result: Option<Outcome>,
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
            Operation::Clean => self.cleanup_result = Some(outcome),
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

    fn section<'a>(&self, i18n: &I18n, operation: Operation) -> Element<'a, Message> {
        let label = |suffix| i18n.text(&key(operation, suffix));
        let active = self
            .active
            .as_ref()
            .filter(|run| run.operation == operation);
        let section = column![
            text(label("title")).size(18),
            text(label("description")),
            text(label("hint")).size(14).color(colors::TEXT_MUTED),
        ]
        .spacing(spacing::MD);

        let result = match operation {
            Operation::Clean => self.cleanup_result.as_ref(),
            Operation::Optimise => self.optimisation_result.as_ref(),
        };
        let status = match active {
            Some(run) => Some(match run.cancellation {
                Cancellation::Available => (label("running"), colors::INFO),
                Cancellation::Requested => (label("interrupting"), colors::INFO),
                Cancellation::Failed => (label("interrupt-failed"), colors::DANGER),
            }),
            None => result.map(|outcome| match outcome {
                Outcome::Freed(amount) => {
                    let mut args = FluentArgs::new();
                    args.set("amount", amount.as_str());
                    (
                        i18n.with_args(&key(operation, "freed"), &args),
                        colors::SUCCESS,
                    )
                }
                Outcome::Empty => (i18n.text("store-clean-empty"), colors::SUCCESS),
                Outcome::Completed => (label("completed"), colors::SUCCESS),
                Outcome::Interrupted => (label("interrupted"), colors::WARNING),
                Outcome::Failed => (label("failed"), colors::DANGER),
            }),
        };
        let can_cancel = active.is_some_and(|run| run.cancellation != Cancellation::Requested);
        let actions = row![
            space().width(Fill),
            button(text(i18n.text("store-maintenance-cancel")))
                .style(buttons::secondary)
                .padding([7, 12])
                .on_press_maybe(can_cancel.then_some(Message::Cancel(operation))),
            button(text(label("start")))
                .style(buttons::primary)
                .padding([7, 12])
                .on_press_maybe((!self.running()).then_some(Message::Start(operation))),
        ]
        .spacing(spacing::MD);
        section
            .push(status.map(|(label, color)| text(label).color(color)))
            .push(actions)
            .into()
    }
}

fn key(operation: Operation, suffix: &str) -> String {
    let prefix = match operation {
        Operation::Clean => "store-clean",
        Operation::Optimise => "store-optimise",
    };
    format!("{prefix}-{suffix}")
}
