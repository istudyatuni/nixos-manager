use iced::{Task, futures::SinkExt, stream};
use tokio::sync::mpsc;

use super::{App, Message};
use crate::{
    store_clean,
    ui::screens::{
        Screen,
        store_clean::{Cancellation, Message as Action, State},
    },
};

impl App {
    pub(super) fn update_store_clean(&mut self, action: Action) -> Task<Message> {
        if !matches!(self.screen, Screen::StoreClean) {
            return Task::none();
        }
        match action {
            Action::Close => self.screen = Screen::Overview,
            Action::Cancel => self.store_clean.interrupt(),
            Action::Clean if !self.is_busy() => {
                self.overview.journal_expanded = true;
                let (sender, interrupt) = mpsc::channel(1);
                self.store_clean = State::Running {
                    interrupt: sender,
                    cancellation: Cancellation::Available,
                };
                let runner = self.commands.clone();
                return Task::run(
                    stream::channel(1, async move |mut events| {
                        let result =
                            store_clean::run(&runner, store_clean::command(), interrupt, || {
                                let mut events = events.clone();
                                async move {
                                    let _ = events.send(Message::StoreCleanInterruptFailed).await;
                                }
                            })
                            .await;
                        let _ = events.send(Message::StoreCleanFinished(result)).await;
                    }),
                    std::convert::identity,
                );
            }
            Action::Clean => {}
        }
        Task::none()
    }
}
