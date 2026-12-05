use fluent_bundle::FluentArgs;
use iced::{
    Center, Element, Fill, Shrink,
    widget::{button, column, row, scrollable, space, text},
};
use tokio::sync::mpsc;

use crate::{
    i18n::I18n,
    store_clean::Outcome,
    ui::{
        components::icon_button,
        modal,
        style::{buttons, colors, spacing},
    },
};

#[derive(Clone)]
pub enum Message {
    Close,
    Clean,
    Cancel,
}

#[derive(Default)]
pub enum State {
    #[default]
    Idle,
    Running {
        interrupt: mpsc::Sender<()>,
        cancellation: Cancellation,
    },
    Finished(Outcome),
}

#[derive(PartialEq, Eq)]
pub enum Cancellation {
    Available,
    Requested,
    Failed,
}

impl State {
    pub fn running(&self) -> bool {
        matches!(self, Self::Running { .. })
    }

    pub fn interrupt(&mut self) {
        if let Self::Running {
            interrupt,
            cancellation,
        } = self
            && *cancellation != Cancellation::Requested
            && interrupt.try_send(()).is_ok()
        {
            *cancellation = Cancellation::Requested;
        }
    }

    pub fn view<'a>(&'a self, i18n: &'a I18n) -> Element<'a, Message> {
        modal::dialog(
            move || {
                let header = row![
                    text(i18n.text("store-clean-title")).size(22),
                    space().width(Fill),
                    icon_button::close(i18n.text("app-close"), Some(Message::Close))
                ]
                .align_y(Center)
                .spacing(spacing::LG);
                let mut body = column![
                    text(i18n.text("store-clean-description")),
                    text(i18n.text("store-clean-hint"))
                        .size(14)
                        .color(colors::TEXT_MUTED)
                ]
                .spacing(spacing::MD);
                if let Some((label, color)) = self.status(i18n) {
                    body = body.push(text(label).color(color));
                }
                let can_cancel = matches!(
                    self,
                    Self::Running {
                        cancellation: Cancellation::Available | Cancellation::Failed,
                        ..
                    }
                );
                let actions = row![
                    space().width(Fill),
                    button(text(i18n.text("store-clean-cancel")))
                        .style(buttons::secondary)
                        .padding([7, 12])
                        .on_press_maybe(can_cancel.then_some(Message::Cancel)),
                    button(text(i18n.text("store-clean-start")))
                        .style(buttons::primary)
                        .padding([7, 12])
                        .on_press_maybe((!self.running()).then_some(Message::Clean))
                ]
                .spacing(spacing::MD);
                column![header, scrollable(body).height(Shrink), actions]
                    .spacing(spacing::LG)
                    .into()
            },
            Some(Message::Close),
        )
    }

    fn status(&self, i18n: &I18n) -> Option<(String, iced::Color)> {
        let (key, color) = match self {
            Self::Idle => return None,
            Self::Running { cancellation, .. } => match cancellation {
                Cancellation::Available => ("store-clean-running", colors::INFO),
                Cancellation::Requested => ("store-clean-interrupting", colors::INFO),
                Cancellation::Failed => ("store-clean-interrupt-failed", colors::DANGER),
            },
            Self::Finished(outcome) => match outcome {
                Outcome::Freed(amount) => {
                    let mut args = FluentArgs::new();
                    args.set("amount", amount.as_str());
                    return Some((i18n.with_args("store-clean-freed", &args), colors::SUCCESS));
                }
                Outcome::Empty => ("store-clean-empty", colors::SUCCESS),
                Outcome::Completed => ("store-clean-completed", colors::SUCCESS),
                Outcome::Interrupted => ("store-clean-interrupted", colors::WARNING),
                Outcome::Failed => ("store-clean-failed", colors::DANGER),
            },
        };
        Some((i18n.text(key), color))
    }
}
