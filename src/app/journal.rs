use iced::Task;

use super::{App, Message};
use crate::{session_log::archive, ui::screens::Screen};

impl App {
    pub(super) fn open_journal_history(&mut self) -> Task<Message> {
        self.settings_menu_open = false;
        self.overview.actions_menu_open = false;
        let request = self.overview.journal_history.open_menu();
        let current = self.current_session_history.clone();
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || archive::list(current.as_deref()).ok())
                    .await
                    .ok()
                    .flatten()
            },
            move |sessions| Message::JournalHistoryListed(request, sessions),
        )
    }

    pub(super) fn select_journal_history(&mut self, index: usize) -> Task<Message> {
        let Some((request, session)) = self.overview.journal_history.select(index) else {
            return Task::none();
        };
        self.overview.journal_expanded = true;
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || session.read().ok())
                    .await
                    .ok()
                    .flatten()
            },
            move |lines| Message::ArchivedJournalLoaded(request, lines),
        )
    }

    pub(super) fn request_journal_deletion(&mut self) -> Task<Message> {
        let Some((request, session)) = self.overview.journal_history.deletion_target() else {
            return Task::none();
        };
        if session.actions > 0 {
            self.screen = Screen::ConfirmJournalDeletion {
                request,
                actions: session.actions,
                errors: session.errors,
            };
            self.settings_menu_open = false;
            self.overview.actions_menu_open = false;
            self.overview.journal_history.dismiss_menu();
            return Task::none();
        }
        self.delete_archived_journal(request)
    }

    pub(super) fn delete_archived_journal(&mut self, request: u64) -> Task<Message> {
        let Some(session) = self.overview.journal_history.start_deleting(request) else {
            return Task::none();
        };
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || session.remove())
                    .await
                    .map_err(std::io::Error::other)
                    .and_then(|result| result)
                    .map_err(|error| error.kind())
            },
            Message::ArchivedJournalDeleted,
        )
    }
}
