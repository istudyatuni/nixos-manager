use std::sync::Arc;

use iced::{Task, futures::SinkExt, stream, window};
use tokio::sync::mpsc;

use crate::{
    rebuild,
    ui::screens::{Screen, overview},
};

use super::{
    App, Message,
    notifications::{Level, TimedOperation},
};

impl App {
    pub(super) fn start_rebuild(&mut self) -> Task<Message> {
        let cached = self.current_build().cloned();
        let needs_build = cached.is_none();
        let steps = self.steps;
        if self.is_busy()
            || !matches!(self.screen, Screen::Overview)
            || !self.working_copy.matches_revision
            || (!needs_build && !steps.applies())
            || self
                .rebuild_tools
                .missing(needs_build, steps)
                .next()
                .is_some()
        {
            return Task::none();
        }
        let Some(config) = self.config.clone() else {
            return Task::none();
        };
        self.start_run(
            rebuild::Request::Repository {
                config: Box::new(config),
                steps,
                cached,
            },
            steps,
        )
    }

    pub(super) fn start_run(
        &mut self,
        request: rebuild::Request,
        steps: rebuild::Steps,
    ) -> Task<Message> {
        let (interrupt_request, interrupt) = mpsc::channel(1);
        self.rebuild_interrupt = Some(interrupt_request);
        let ready = matches!(&request, rebuild::Request::Ready(_));
        self.rebuild = Some(rebuild::Run::new(steps, ready));
        self.start_operation_timer(TimedOperation::Rebuild);
        self.history_generation += 1;
        self.history_refreshing = false;
        self.overview.set_journal_expanded(true);
        self.overview.set_rebuild_error(&self.i18n, None);
        let mut runner = self.commands.clone();
        if let rebuild::Request::Repository { config, .. } = &request {
            self.invalidate_repository_check();
            runner = runner.with_secret(config.token.clone());
        }
        Task::run(
            stream::channel(16, async move |mut sender| {
                let outcome = rebuild::run(&runner, request, interrupt, |event| {
                    let mut sender = sender.clone();
                    async move {
                        let _ = sender.send(event).await;
                    }
                })
                .await;
                let _ = sender.send(rebuild::Event::Finished(outcome)).await;
            }),
            Message::Rebuild,
        )
    }

    pub(super) fn update_rebuild(&mut self, event: rebuild::Event) -> Task<Message> {
        if let Some(run) = self.rebuild.as_mut().filter(|run| run.is_running()) {
            match event {
                rebuild::Event::Inspected(status) => {
                    self.working_copy = status;
                    self.refresh_repository_status();
                }
                rebuild::Event::Started(step) => run.step = step,
                rebuild::Event::SleepInhibited(active) => run.sleep_inhibited = active,
                rebuild::Event::DownloadProgress(progress) => run.download = progress,
                rebuild::Event::Built(build) => self.built = Some(build),
                rebuild::Event::InterruptFailed => {
                    run.interrupting = false;
                    if !matches!(&self.screen, Screen::CacheSettings(state) if state.busy()) {
                        self.pending_close = None;
                    }
                }
                rebuild::Event::Finished(outcome) => {
                    run.outcome = Some(outcome);
                    if run.succeeded() {
                        self.overview.set_journal_expanded(false);
                    }
                    if run.succeeded() || run.failed() {
                        self.download = overview::DownloadStatus::Idle;
                        self.overview.set_download_error(&self.i18n, &self.download);
                    }
                    if !run.ready && matches!(outcome, Err(rebuild::Error::BuildResult)) {
                        self.built = None;
                    }
                    self.rebuild_interrupt = None;
                    if !matches!(&self.screen, Screen::CacheSettings(state) if state.busy())
                        && let Some(id) = self.pending_close.take()
                    {
                        self.operation_timer = None;
                        return window::close(id);
                    }
                    self.overview.set_rebuild_error(&self.i18n, Some(run));
                    let repository = !run.ready;
                    let notification = self.notify_completion(TimedOperation::Rebuild, |app| {
                        let level = match outcome {
                            Ok(()) => Level::Info,
                            Err(rebuild::Error::Cancelled | rebuild::Error::Interrupted) => {
                                return None;
                            }
                            Err(_) => Level::Error,
                        };
                        let run = app.rebuild.as_ref()?;
                        Some((level, overview::rebuild_status(&app.i18n, run).0))
                    });
                    let history = self.refresh_history();
                    let inspect = if repository {
                        self.inspect_repository()
                    } else {
                        Task::none()
                    };
                    return Task::batch([history, inspect, notification]);
                }
            }
        }
        Task::none()
    }

    pub(super) fn interrupt_rebuild(&mut self) {
        if let (Some(run), Some(interrupt)) = (&mut self.rebuild, &self.rebuild_interrupt)
            && run.is_running()
            && !run.interrupting
            && interrupt.try_send(()).is_ok()
        {
            run.interrupting = true;
        }
    }

    pub(super) fn current_build(&self) -> Option<&Arc<rebuild::Build>> {
        self.built
            .as_ref()
            .filter(|build| build.matches_worktree(&self.working_copy))
    }
}
