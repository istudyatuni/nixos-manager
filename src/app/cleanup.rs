use iced::{Task, futures::SinkExt, stream};
use tokio::sync::mpsc;

use super::{App, Message};
use crate::ui::screens::{
    Screen,
    store_clean::{Cancellation, Message as Action, Run},
};

impl App {
    pub(super) fn update_store_maintenance(&mut self, action: Action) -> Task<Message> {
        if !matches!(self.screen, Screen::StoreMaintenance) {
            return Task::none();
        }
        match action {
            Action::Close => self.screen = Screen::Overview,
            Action::Cancel(operation) => {
                if let Some(run) = self.store_maintenance.active_run(operation) {
                    run.interrupt();
                }
            }
            Action::Start(operation) if !self.is_busy() => {
                self.overview.set_journal_expanded(true);
                let (sender, interrupt) = mpsc::channel(1);
                self.store_maintenance.active = Some(Run {
                    operation,
                    interrupt: sender,
                    cancellation: Cancellation::Available,
                });
                let runner = self.commands.clone();
                return Task::run(
                    stream::channel(1, async move |mut events| {
                        let result = operation
                            .run(&runner, interrupt, || {
                                let mut events = events.clone();
                                async move {
                                    let _ = events
                                        .send(Message::StoreMaintenanceInterruptFailed(operation))
                                        .await;
                                }
                            })
                            .await;
                        let _ = events
                            .send(Message::StoreMaintenanceFinished(operation, result))
                            .await;
                    }),
                    std::convert::identity,
                );
            }
            Action::Start(_) => {}
        }
        Task::none()
    }
}
