use chrono::{DateTime, Utc};
use fluent_bundle::FluentArgs;
use iced::{
    Center, Element, Fill, Right, padding,
    widget::{column, container, row, scrollable, text},
};

use super::{Message, Output};
use crate::{
    command_runner::LogLine,
    i18n::I18n,
    session_log::archive::Session,
    ui::{
        components::{icon, icon_button, menu, popup},
        style::{buttons, colors, containers, spacing},
    },
};

enum Load<T> {
    Pending,
    Ready(T),
    Failed,
}

impl<T> From<Option<T>> for Load<T> {
    fn from(result: Option<T>) -> Self {
        result.map_or(Self::Failed, Self::Ready)
    }
}

struct Selection {
    request: u64,
    session: Session,
    log: Load<Output>,
}

#[derive(Default)]
pub struct State {
    request: u64,
    menu: Option<(u64, Load<Vec<Session>>)>,
    selection: Option<Selection>,
}

impl State {
    pub fn open_menu(&mut self) -> u64 {
        self.request += 1;
        self.menu = Some((self.request, Load::Pending));
        self.request
    }

    pub fn dismiss_menu(&mut self) {
        self.menu = None;
    }

    pub fn menu_open(&self) -> bool {
        self.menu.is_some()
    }

    pub fn list_loaded(&mut self, request: u64, sessions: Option<Vec<Session>>) {
        if let Some((pending, load)) = &mut self.menu
            && *pending == request
        {
            *load = sessions.into();
        }
    }

    pub fn select(&mut self, index: usize) -> Option<(u64, Session)> {
        let (_, Load::Ready(sessions)) = self.menu.as_ref()? else {
            return None;
        };
        let session = sessions.get(index)?.clone();
        self.dismiss_menu();
        self.request += 1;
        self.selection = Some(Selection {
            request: self.request,
            session: session.clone(),
            log: Load::Pending,
        });
        Some((self.request, session))
    }

    pub fn log_loaded(&mut self, request: u64, lines: Option<Vec<LogLine>>) {
        if let Some(selection) = &mut self.selection
            && selection.request == request
        {
            selection.log = lines.map(Output::from_archive).into();
        }
    }

    pub fn close(&mut self) {
        self.selection = None;
    }

    pub fn is_viewing(&self) -> bool {
        self.selection.is_some()
    }

    pub(super) fn selection_id(&self) -> Option<u64> {
        self.selection.as_ref().map(|selection| selection.request)
    }

    pub fn output(&self) -> Option<&Output> {
        match &self.selection.as_ref()?.log {
            Load::Ready(output) => Some(output),
            _ => None,
        }
    }

    pub fn output_mut(&mut self) -> Option<&mut Output> {
        match &mut self.selection.as_mut()?.log {
            Load::Ready(output) => Some(output),
            _ => None,
        }
    }

    pub(super) fn notice(&self) -> Option<(&'static str, iced::Color)> {
        match self.selection.as_ref()?.log {
            Load::Pending => Some(("overview-journal-history-loading-log", colors::TEXT_MUTED)),
            Load::Failed => Some(("overview-journal-history-read-error", colors::DANGER)),
            Load::Ready(_) => None,
        }
    }

    pub(super) fn button<'a>(&self, i18n: &I18n, size: f32) -> Element<'a, Message> {
        let trigger = icon_button::sized(
            icon::history(),
            i18n.text("overview-journal-history"),
            Some(Message::OpenJournalHistory),
            buttons::secondary,
            size,
        );
        let selected = self.selection.as_ref().map(|selection| &selection.session);
        let panel = self
            .menu
            .as_ref()
            .map(|(_, load)| menu_panel(i18n, load, selected));
        popup::on_click_below(trigger, panel, Message::DismissJournalHistory, Right)
    }

    pub(super) fn banner<'a>(&self, i18n: &I18n) -> Option<Element<'a, Message>> {
        const HEIGHT: f32 = 24.0;
        let date = self.selection.as_ref()?.session.datetime;
        Some(
            container(
                row![
                    text(local_date(i18n, "overview-journal-history-banner", date))
                        .size(14)
                        .width(Fill)
                        .wrapping(text::Wrapping::None),
                    icon_button::sized(
                        icon::close(),
                        i18n.text("overview-journal-history-close"),
                        Some(Message::CloseArchivedJournal),
                        buttons::bare,
                        HEIGHT,
                    ),
                ]
                .spacing(spacing::MD)
                .align_y(Center),
            )
            .padding(padding::left(spacing::LG).right(spacing::SM))
            .width(Fill)
            .height(HEIGHT)
            .style(containers::journal_banner)
            .into(),
        )
    }
}

fn menu_panel<'a>(
    i18n: &I18n,
    load: &Load<Vec<Session>>,
    selected: Option<&Session>,
) -> Element<'a, Message> {
    let (label, color) = match load {
        Load::Pending => ("overview-journal-history-loading", colors::TEXT_MUTED),
        Load::Failed => ("overview-journal-history-list-error", colors::DANGER),
        Load::Ready(sessions) if sessions.is_empty() => {
            ("overview-journal-history-empty", colors::TEXT_MUTED)
        }
        Load::Ready(sessions) => {
            let items = column(sessions.iter().enumerate().map(|(index, session)| {
                let mut label = column![
                    text(local_date(
                        i18n,
                        "overview-journal-history-date",
                        session.datetime
                    ))
                    .size(14)
                ]
                .spacing(spacing::SM);
                if session.errors > 0 {
                    let mut args = FluentArgs::new();
                    args.set("count", session.errors);
                    label = label.push(
                        text(i18n.with_args("overview-journal-history-errors", &args))
                            .size(12)
                            .color(colors::DANGER),
                    );
                }
                menu::item(
                    label,
                    Some(Message::SelectJournalHistory(index)),
                    selected.is_some_and(|selected| selected.same_file(session)),
                )
            }));
            return container(scrollable(items).spacing(spacing::SM).height(iced::Shrink))
                .width(230)
                .max_height(230)
                .padding(spacing::SM)
                .style(containers::card)
                .into();
        }
    };
    container(text(i18n.text(label)).size(14).color(color))
        .max_width(230)
        .padding(spacing::MD)
        .style(containers::card)
        .into()
}

fn local_date(i18n: &I18n, key: &str, date: DateTime<Utc>) -> String {
    let mut args = FluentArgs::new();
    args.set("timestamp", date.timestamp());
    i18n.with_args(key, &args)
}
