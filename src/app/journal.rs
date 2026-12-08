use iced::Task;

use super::{App, Message};
use crate::session_log::archive;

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
}
