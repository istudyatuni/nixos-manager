use iced::{Task, clipboard, futures::SinkExt, stream};
use tokio::sync::mpsc;

use super::{
    App, Message,
    notifications::{Level, TimedOperation},
};
use crate::store_clean::{DiskUsage, Operation, Outcome};
use crate::ui::screens::{
    Screen,
    store_clean::{Cancellation, Message as Action, Run},
};

impl App {
    pub(super) fn refresh_disk_usage(&mut self) -> Task<Message> {
        self.disk_usage_generation += 1;
        let generation = self.disk_usage_generation;
        self.store_maintenance.disk_usage_loading(&self.i18n);
        Task::perform(
            async {
                tokio::task::spawn_blocking(DiskUsage::read)
                    .await
                    .ok()
                    .flatten()
            },
            move |usage| Message::DiskUsageLoaded(generation, usage),
        )
    }

    pub(super) fn update_store_maintenance(&mut self, action: Action) -> Task<Message> {
        if !matches!(self.screen, Screen::StoreMaintenance) {
            return Task::none();
        }
        match action {
            Action::Close => self.screen = Screen::Overview,
            Action::SelectDiskUsage(action) => {
                return self
                    .store_maintenance
                    .disk_usage
                    .perform(action)
                    .map_or_else(Task::none, clipboard::write_primary);
            }
            Action::SelectDiskAvailable(action) => {
                return self
                    .store_maintenance
                    .disk_available
                    .as_mut()
                    .and_then(|label| label.perform(action))
                    .map_or_else(Task::none, clipboard::write_primary);
            }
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
                self.start_operation_timer(TimedOperation::Store(operation));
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

    pub(super) fn finish_store_operation(
        &mut self,
        operation: Operation,
        outcome: Outcome,
    ) -> Task<Message> {
        if self.store_maintenance.active_run(operation).is_none() {
            return Task::none();
        }
        if matches!(
            outcome,
            Outcome::Estimated(_) | Outcome::Freed(_) | Outcome::Empty | Outcome::Completed
        ) {
            self.overview.set_journal_expanded(false);
        }
        let notification = self.notify_completion(TimedOperation::Store(operation), |app| {
            let (level, key) = match &outcome {
                Outcome::Interrupted => return None,
                Outcome::Failed => (
                    Level::Error,
                    match operation {
                        Operation::Estimate => "store-estimate-failed",
                        Operation::Clean => "store-clean-failed",
                        Operation::Optimise => "store-optimise-failed",
                    },
                ),
                Outcome::Empty => (Level::Info, "store-clean-empty"),
                _ => (
                    Level::Info,
                    match operation {
                        Operation::Estimate => "store-estimate-completed",
                        Operation::Clean => "store-clean-completed",
                        Operation::Optimise => "store-optimise-completed",
                    },
                ),
            };
            Some((level, app.i18n.text(key)))
        });
        self.store_maintenance.finish(operation, outcome);
        let follow_up = if self.pending_close.is_none()
            && matches!(self.screen, Screen::StoreMaintenance)
            && operation != Operation::Estimate
        {
            self.refresh_disk_usage()
        } else {
            self.finish_pending_close()
        };
        Task::batch([follow_up, notification])
    }
}
