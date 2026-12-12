use std::{
    env, io,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use iced::{
    Event, Subscription, Task, Theme, clipboard, event, futures::stream::unfold, keyboard,
    widget::operation, window,
};
use tokio::sync::mpsc;

use crate::{
    attic,
    command_runner::{CommandRunner, LogLine},
    config::{Config, DEFAULT_UI_SCALE, LoadError, SaveError, default_empty_log_retention},
    git,
    i18n::I18n,
    rebuild::{self, history::Snapshot},
    session_log::{LogSender, SessionLocation, archive, retention},
    store_clean::{DiskUsage, Operation, Outcome},
    ui::{
        screens::{
            Screen, build_history, cache_settings, overview, settings as settings_screen,
            store_clean,
        },
        style,
    },
};

mod build;
mod cache;
mod cleanup;
mod external_config;
mod history;
mod journal;
mod notifications;
mod repository;
mod settings;
mod view;

#[cfg(test)]
mod tests;

pub struct App {
    screen: Screen,
    settings_menu_open: bool,
    i18n: I18n,
    theme: Theme,
    monitor_scale: f32,
    home: Option<PathBuf>,
    config: Option<Config>,
    cache: Result<Option<attic::Metadata>, attic::LoadError>,
    cache_expiration_warning: Option<attic::ExpirationWarning>,
    loading: bool,
    load_error: bool,
    steps: rebuild::Steps,
    git_available: bool,
    rebuild_tools: rebuild::Tools,
    working_copy: git::WorkingCopy,
    download: overview::DownloadStatus,
    rebuild: Option<rebuild::Run>,
    built: Option<Arc<rebuild::Build>>,
    history: Option<Snapshot>,
    history_generation: u64,
    history_refreshing: bool,
    rebuild_interrupt: Option<mpsc::Sender<()>>,
    store_maintenance: store_clean::State,
    disk_usage_generation: u64,
    pending_close: Option<window::Id>,
    operation_timer: Option<(notifications::TimedOperation, Instant)>,
    overview: overview::State,
    current_session: Option<Arc<SessionLocation>>,
    commands: CommandRunner,
    checking_repository: bool,
    repository_generation: u64,
    settings_lookup_generation: u64,
}

#[derive(Clone)]
pub enum Message {
    WindowCloseRequested(window::Id),
    ReadWindowScale(window::Id),
    WindowScale(f32),
    OpenSettingsMenu,
    OpenSettings,
    OpenRepositorySettings,
    OpenCacheSettings,
    ExternalConfig(crate::ui::screens::external_config::Message),
    BuildHistory(build_history::Message),
    StoreMaintenance(store_clean::Message),
    DiskUsageLoaded(u64, Option<DiskUsage>),
    StoreMaintenanceFinished(Operation, Outcome),
    StoreMaintenanceInterruptFailed(Operation),
    HistoryRead(u64, Snapshot),
    HistoryLoaded(u64, Snapshot),
    HistoryRemoved(Result<(), rebuild::Error>),
    Overview(overview::Message),
    CacheSettings(cache_settings::Message),
    Settings(settings_screen::Message),
    FocusDialogInput(bool),
    DismissDialog,
    SettingsLocalBranches(u64, Option<Vec<git::Branch>>),
    SettingsBranchesRemoved(bool),
    SettingsRemoteRefs(u64, Result<git::RemoteRefs, git::RemoteBranchesError>),
    Loaded(
        Result<Option<Config>, LoadError>,
        Result<Option<attic::Metadata>, attic::LoadError>,
        bool,
        rebuild::Tools,
    ),
    Saved(Result<Config, SaveError>),
    CacheConnected(Result<attic::Metadata, attic::Failure>),
    CacheForgotten(bool),
    CacheGuideOpened(bool),
    Downloaded(Result<(git::WorkingCopy, git::DownloadChange), git::Error>),
    CommandLogs(Vec<LogLine>),
    JournalHistoryListed(u64, Option<Vec<archive::Session>>),
    ArchivedJournalLoaded(u64, Option<Vec<LogLine>>),
    ConfirmJournalDeletion,
    ArchivedJournalDeleted(Result<(), io::ErrorKind>),
    Rebuild(rebuild::Event),
    RepositoryInspected(u64, git::WorkingCopy),
}

impl App {
    pub fn boot(
        config: Result<Option<Config>, LoadError>,
        log: Option<LogSender>,
    ) -> (Self, Task<Message>) {
        let (journal, receiver) = mpsc::channel(256);
        let app = Self {
            screen: Screen::Overview,
            settings_menu_open: false,
            i18n: I18n::system(),
            theme: style::theme(),
            monitor_scale: 1.0,
            home: env::home_dir(),
            config: None,
            cache: Ok(None),
            cache_expiration_warning: None,
            loading: true,
            load_error: false,
            steps: rebuild::Steps::default(),
            git_available: false,
            rebuild_tools: rebuild::Tools::default(),
            working_copy: git::WorkingCopy::default(),
            download: overview::DownloadStatus::Idle,
            rebuild: None,
            built: None,
            history: None,
            history_generation: 0,
            history_refreshing: false,
            rebuild_interrupt: None,
            store_maintenance: store_clean::State::default(),
            disk_usage_generation: 0,
            pending_close: None,
            operation_timer: None,
            overview: overview::State::default(),
            current_session: log.as_ref().map(LogSender::location),
            commands: CommandRunner::new(journal).with_session_log(log),
            checking_repository: false,
            repository_generation: 0,
            settings_lookup_generation: 0,
        };
        let runner = app.commands.clone();
        let home = app.home.clone();
        let cleanup = config.as_ref().map_or_else(
            |_| Task::none(),
            |config| {
                let (retention, empty_retention) = config.as_ref().map_or_else(
                    || (Default::default(), default_empty_log_retention()),
                    |config| (config.log_retention, config.empty_log_retention),
                );
                Task::future(async move {
                    if let Err(error) = tokio::task::spawn_blocking(move || {
                        retention::clean(retention, empty_retention)
                    })
                    .await
                    .unwrap_or_else(|error| Err(std::io::Error::other(error)))
                    {
                        eprintln!("nixos-manager: could not clean up session logs: {error}");
                    }
                })
                .discard()
            },
        );
        let load = Task::perform(
            async move {
                let (cache, rebuild_tools) = tokio::task::spawn_blocking(move || {
                    (attic::load(home.as_deref()), rebuild::Tools::detect())
                })
                .await
                .unwrap_or((Err(attic::LoadError), rebuild::Tools::default()));
                let runner = match &config {
                    Ok(Some(config)) => runner.with_secret(config.token.clone()),
                    _ => runner,
                };
                let git_available = git::available(&runner).await;
                (config, cache, git_available, rebuild_tools)
            },
            |(result, cache, git_available, rebuild_tools)| {
                Message::Loaded(result, cache, git_available, rebuild_tools)
            },
        );
        let journal = Task::run(
            unfold(receiver, |mut receiver| async move {
                const MAX_BATCH: usize = 1024;
                let mut lines = vec![receiver.recv().await?];
                // Group bursts so the UI can lay out several lines in one update.
                let deadline = tokio::time::Instant::now() + Duration::from_millis(16);
                while lines.len() < MAX_BATCH {
                    let remaining = MAX_BATCH - lines.len();
                    match tokio::time::timeout_at(
                        deadline,
                        receiver.recv_many(&mut lines, remaining),
                    )
                    .await
                    {
                        Ok(count) if count > 0 => {}
                        _ => break,
                    }
                }
                Some((lines, receiver))
            }),
            Message::CommandLogs,
        );
        (app, Task::batch([load, journal, cleanup]))
    }

    pub fn title(&self) -> String {
        self.i18n.text("app-title")
    }

    pub fn theme(&self) -> Theme {
        self.theme.clone()
    }

    pub fn scale_factor(&self) -> f32 {
        let scale = match &self.screen {
            Screen::Overview
            | Screen::ConfirmJournalDeletion { .. }
            | Screen::StoreMaintenance
            | Screen::CacheSettings(_)
            | Screen::ExternalConfig(_)
            | Screen::BuildHistory(_) => self
                .config
                .as_ref()
                .map_or(DEFAULT_UI_SCALE, |config| config.ui_scale),
            Screen::Settings(state) => state.ui_scale(),
        };
        f32::from(scale) / 100.0
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let window_events = window::events().filter_map(|(id, event)| match event {
            window::Event::Opened { .. } | window::Event::Rescaled(_) => {
                Some(Message::ReadWindowScale(id))
            }
            window::Event::CloseRequested => Some(Message::WindowCloseRequested(id)),
            _ => None,
        });
        let cache = matches!(self.screen, Screen::CacheSettings(_));
        let history = matches!(self.screen, Screen::BuildHistory(_));
        if self.settings_menu_open
            || self.overview.actions_menu_open
            || self.overview.journal_history.menu_open()
            || history
            || matches!(self.screen, Screen::ExternalConfig(_))
            || matches!(self.screen, Screen::ConfirmJournalDeletion { .. })
            || matches!(self.screen, Screen::StoreMaintenance)
            || cache
            || matches!(&self.screen, Screen::Settings(state) if !state.saving())
        {
            Subscription::batch([
                window_events,
                event::listen_with(|event, status, _| match (event, status) {
                    (
                        Event::Keyboard(keyboard::Event::KeyPressed {
                            key: keyboard::Key::Named(keyboard::key::Named::Tab),
                            modifiers,
                            ..
                        }),
                        event::Status::Ignored,
                    ) => Some(Message::FocusDialogInput(modifiers.shift())),
                    (
                        Event::Keyboard(keyboard::Event::KeyPressed {
                            key: keyboard::Key::Named(keyboard::key::Named::Escape),
                            repeat: false,
                            ..
                        }),
                        event::Status::Ignored,
                    ) => Some(Message::DismissDialog),
                    _ => None,
                }),
            ])
        } else if matches!(self.screen, Screen::Overview) {
            Subscription::batch([
                window_events,
                event::listen_with(|event, _, _| {
                    let Event::Keyboard(keyboard::Event::KeyPressed {
                        key,
                        physical_key,
                        modifiers,
                        repeat: false,
                        ..
                    }) = event
                    else {
                        return None;
                    };
                    let action = if modifiers == keyboard::Modifiers::CTRL
                        && key.to_latin(physical_key) == Some('f')
                    {
                        overview::SearchAction::Open
                    } else if key == keyboard::Key::Named(keyboard::key::Named::Escape) {
                        overview::SearchAction::Close
                    } else {
                        return None;
                    };
                    Some(Message::Overview(overview::Message::SearchJournal(action)))
                }),
            ])
        } else {
            window_events
        }
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::ReadWindowScale(id) => {
                return window::scale_factor(id).map(Message::WindowScale);
            }
            Message::WindowScale(scale) => self.monitor_scale = scale,
            Message::ExternalConfig(action) => return self.update_external_config(action),
            Message::Overview(overview::Message::OpenExternalConfig) => {
                if self.actions_available() && matches!(self.screen, Screen::Overview) {
                    return self.open_external_config();
                }
            }
            Message::WindowCloseRequested(id)
                if matches!(self.screen, Screen::ExternalConfig(_)) =>
            {
                return self.close_external_window(id);
            }
            Message::WindowCloseRequested(id) => {
                self.pending_close = Some(id);
                return self.finish_pending_close();
            }
            Message::OpenSettingsMenu
                if self.settings_available() && matches!(self.screen, Screen::Overview) =>
            {
                self.overview.actions_menu_open = false;
                self.overview.journal_history.dismiss_menu();
                self.settings_menu_open = true;
            }
            Message::Overview(overview::Message::OpenActionsMenu)
                if self.actions_available() && matches!(self.screen, Screen::Overview) =>
            {
                self.settings_menu_open = false;
                self.overview.journal_history.dismiss_menu();
                self.overview.actions_menu_open = true;
            }
            Message::Overview(overview::Message::CloseActionsMenu) => {
                self.overview.actions_menu_open = false;
            }
            Message::Overview(overview::Message::OpenBuildHistory)
                if !self.loading && !self.is_busy() && matches!(self.screen, Screen::Overview) =>
            {
                self.settings_menu_open = false;
                self.overview.actions_menu_open = false;
                self.screen = Screen::BuildHistory(build_history::State::default());
                return self.refresh_history();
            }
            Message::Overview(overview::Message::OpenStoreMaintenance)
                if self.actions_available() && matches!(self.screen, Screen::Overview) =>
            {
                self.settings_menu_open = false;
                self.overview.actions_menu_open = false;
                self.screen = Screen::StoreMaintenance;
                return self.refresh_disk_usage();
            }
            Message::DiskUsageLoaded(generation, usage) => {
                if generation == self.disk_usage_generation {
                    self.store_maintenance.disk_usage_loaded(&self.i18n, usage);
                }
            }
            Message::StoreMaintenance(message) => return self.update_store_maintenance(message),
            Message::StoreMaintenanceInterruptFailed(operation) => {
                if let Some(run) = self.store_maintenance.active_run(operation) {
                    run.cancellation = store_clean::Cancellation::Failed;
                    self.pending_close = None;
                }
            }
            Message::StoreMaintenanceFinished(operation, outcome) => {
                return self.finish_store_operation(operation, outcome);
            }
            Message::BuildHistory(message) => return self.update_history(message),
            Message::HistoryRead(generation, snapshot) => {
                return self.history_read(generation, snapshot);
            }
            Message::HistoryLoaded(generation, snapshot) => {
                self.history_loaded(generation, snapshot)
            }
            Message::HistoryRemoved(result) => return self.history_removed(result),
            Message::OpenCacheSettings
                if self.settings_available() && matches!(self.screen, Screen::Overview) =>
            {
                self.settings_menu_open = false;
                self.overview.actions_menu_open = false;
                self.screen = Screen::CacheSettings(Box::new(cache_settings::State::new(
                    self.cache.as_ref().ok().and_then(Option::as_ref),
                    attic::available(env::var_os("PATH").as_deref()),
                )));
            }
            Message::OpenSettings | Message::OpenRepositorySettings
                if self.settings_available() && matches!(self.screen, Screen::Overview) =>
            {
                self.settings_menu_open = false;
                self.overview.actions_menu_open = false;
                let section = if matches!(message, Message::OpenRepositorySettings) {
                    settings_screen::Section::Repository
                } else {
                    settings_screen::Section::General
                };
                self.screen = Screen::Settings(Box::new(settings_screen::State::new(
                    section,
                    self.config.as_ref(),
                    self.home.as_deref(),
                    self.git_available,
                )));
                if section == settings_screen::Section::Repository {
                    return self.lookup_settings_branches(None);
                }
            }
            Message::Overview(overview::Message::SetBoot(boot)) => {
                if !self.is_busy() {
                    self.steps.boot = boot;
                }
            }
            Message::Overview(overview::Message::SetActivate(activate)) => {
                if !self.is_busy() {
                    self.steps.activate = activate;
                }
            }
            Message::Overview(overview::Message::Download) => return self.download_repository(),
            Message::Downloaded(result) => return self.download_finished(result),
            Message::Overview(overview::Message::Rebuild) => return self.start_rebuild(),
            Message::Overview(overview::Message::InterruptRebuild) => {
                self.interrupt_rebuild();
            }
            Message::Overview(overview::Message::InterruptStore(operation)) => {
                if let Some(run) = self.store_maintenance.active_run(operation) {
                    run.interrupt();
                }
            }
            Message::Overview(overview::Message::ToggleJournal) => {
                self.overview.toggle_journal();
            }
            Message::Overview(overview::Message::SearchJournal(action)) => {
                return self.overview.update_search(action).map(Message::Overview);
            }
            Message::Overview(overview::Message::OpenJournalHistory)
                if matches!(self.screen, Screen::Overview) =>
            {
                return self.open_journal_history();
            }
            Message::Overview(overview::Message::DismissJournalHistory) => {
                self.overview.journal_history.dismiss_menu();
            }
            Message::Overview(overview::Message::SelectJournalHistory(index))
                if matches!(self.screen, Screen::Overview) =>
            {
                return self.select_journal_history(index);
            }
            Message::Overview(overview::Message::CloseArchivedJournal) => {
                self.overview.close_archived_journal();
            }
            Message::JournalHistoryListed(request, sessions) => {
                self.overview.journal_history.list_loaded(request, sessions);
            }
            Message::ArchivedJournalLoaded(request, lines) => {
                self.overview.journal_history.log_loaded(request, lines);
            }
            Message::ArchivedJournalDeleted(result) => {
                if self.overview.journal_history.finish_deleting(result) {
                    self.overview.close_archived_journal();
                }
            }
            Message::Overview(overview::Message::CopyJournal) => {
                return self
                    .overview
                    .journal_text()
                    .map_or_else(Task::none, clipboard::write);
            }
            Message::Overview(overview::Message::ClearJournal) => self.overview.clear_journal(),
            Message::Overview(overview::Message::DeleteArchivedJournal)
                if matches!(self.screen, Screen::Overview) =>
            {
                return self.request_journal_deletion();
            }
            Message::ConfirmJournalDeletion => {
                if let Screen::ConfirmJournalDeletion { request, .. } = self.screen {
                    self.screen = Screen::Overview;
                    return self.delete_archived_journal(request);
                }
            }
            Message::Overview(overview::Message::SelectText(target, action)) => {
                return self
                    .overview
                    .update_selection(target, action)
                    .map_or_else(Task::none, clipboard::write_primary);
            }
            Message::CommandLogs(lines) => self.overview.append_journal(lines),
            Message::Rebuild(event) => return self.update_rebuild(event),
            Message::RepositoryInspected(generation, status) => {
                self.repository_inspected(generation, status);
            }
            Message::Loaded(result, cache, git_available, rebuild_tools) => {
                self.loading = false;
                self.git_available = git_available;
                self.rebuild_tools = rebuild_tools;
                self.set_cache(cache, attic::now());
                match result {
                    Ok(Some(config)) => {
                        self.i18n.set_language(config.language);
                        self.overview.set_journal_line_limit(config.log_line_limit);
                        self.config = Some(config);
                    }
                    Ok(None) => {}
                    Err(LoadError) => self.load_error = true,
                }
                self.refresh_repository_status();
                return Task::batch([self.refresh_history(), self.inspect_repository()]);
            }
            Message::CacheSettings(message) => return self.update_cache_settings(message),
            Message::CacheConnected(result) => return self.cache_connected(result),
            Message::CacheForgotten(succeeded) => return self.cache_forgotten(succeeded),
            Message::CacheGuideOpened(succeeded) => self.cache_guide_opened(succeeded),
            Message::Settings(message) => return self.update_settings(message),
            Message::DismissDialog => match self.screen {
                Screen::Overview => {
                    self.settings_menu_open = false;
                    self.overview.actions_menu_open = false;
                    self.overview.journal_history.dismiss_menu();
                }
                Screen::ExternalConfig(ref mut state) => {
                    if state.history_open {
                        state.history_open = false;
                    } else if !state.busy && !state.dirty() && state.confirm.is_none() {
                        self.screen = Screen::Overview;
                    }
                }
                Screen::StoreMaintenance | Screen::ConfirmJournalDeletion { .. } => {
                    self.screen = Screen::Overview;
                }
                Screen::BuildHistory(_) => {
                    return self.update_history(build_history::Message::Dismiss);
                }
                Screen::CacheSettings(_) => {
                    return self.update_cache_settings(cache_settings::Message::Close);
                }
                Screen::Settings(_) => {
                    return self.update_settings(settings_screen::Message::Cancel);
                }
            },
            Message::FocusDialogInput(reverse) => {
                if matches!(&self.screen, Screen::Settings(state) if !state.saving())
                    || matches!(&self.screen, Screen::CacheSettings(state) if !state.busy())
                    || matches!(
                        self.screen,
                        Screen::ExternalConfig(_)
                            | Screen::BuildHistory(_)
                            | Screen::StoreMaintenance
                            | Screen::ConfirmJournalDeletion { .. }
                    )
                {
                    return if reverse {
                        operation::focus_previous()
                    } else {
                        operation::focus_next()
                    };
                }
            }
            Message::SettingsLocalBranches(generation, branches) => {
                self.settings_local_branches_loaded(generation, branches);
            }
            Message::SettingsBranchesRemoved(success) => {
                return self.settings_branches_removed(success);
            }
            Message::SettingsRemoteRefs(generation, result) => {
                return self.settings_remote_refs_loaded(generation, result);
            }
            Message::Saved(result) => return self.settings_saved(result),
            Message::OpenSettingsMenu
            | Message::OpenSettings
            | Message::OpenRepositorySettings
            | Message::OpenCacheSettings
            | Message::Overview(overview::Message::OpenActionsMenu)
            | Message::Overview(overview::Message::OpenStoreMaintenance)
            | Message::Overview(overview::Message::OpenBuildHistory)
            | Message::Overview(overview::Message::OpenJournalHistory)
            | Message::Overview(overview::Message::DeleteArchivedJournal)
            | Message::Overview(overview::Message::SelectJournalHistory(_)) => {}
        }
        Task::none()
    }

    fn actions_available(&self) -> bool {
        !self.loading && (!self.is_busy() || self.store_maintenance.running())
    }

    fn settings_available(&self) -> bool {
        !self.loading && !self.store_maintenance.running()
    }

    fn is_busy(&self) -> bool {
        self.store_maintenance.running()
            || self.download.is_running()
            || self.rebuild.as_ref().is_some_and(rebuild::Run::is_running)
            || matches!(&self.screen, Screen::Settings(state) if state.removing_branches())
            || matches!(&self.screen, Screen::BuildHistory(state) if state.removing())
    }

    fn finish_pending_close(&mut self) -> Task<Message> {
        let Some(id) = self.pending_close else {
            return Task::none();
        };
        if matches!(&self.screen, Screen::CacheSettings(state) if state.busy()) {
            return Task::none();
        }
        if matches!(&self.screen, Screen::BuildHistory(state) if state.removing())
            || matches!(&self.screen, Screen::Settings(state) if state.removing_branches())
        {
            return Task::none();
        }
        if let Some(run) = &mut self.store_maintenance.active {
            run.interrupt();
            return Task::none();
        }
        if self.rebuild.as_ref().is_some_and(rebuild::Run::is_running) {
            self.interrupt_rebuild();
            return Task::none();
        }
        self.pending_close = None;
        window::close(id)
    }
}
