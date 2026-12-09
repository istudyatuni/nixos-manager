use std::{
    num::{NonZeroU32, NonZeroUsize},
    path::{Path, PathBuf},
};

use fluent_bundle::FluentArgs;
use iced::{
    Center, Element, Fill, Task,
    task::Handle,
    widget::{Column, button, column, row, scrollable, space, text},
};

use crate::{
    config::{
        CONFIG_DIRECTORY, Config, DEFAULT_REPO_PATH, LogRetention, MIN_LOG_LINE_LIMIT,
        NotificationThreshold, RepositoryUrlError, SaveError, display_repo_path, github_repository,
        valid_branch, valid_token,
    },
    git::{self, Branch, RemoteBranchesError, RemoteRefs},
    i18n::{I18n, LanguagePreference},
    ui::{
        components::{icon, icon_button, text_input::text_input},
        modal,
        style::{buttons, colors, spacing},
    },
};

mod branch_removal;
mod general;
mod repository_input;
use repository_input::RepositoryInput;

#[derive(Clone)]
pub enum Message {
    LanguageChanged(LanguagePreference),
    ScaleChanged(u16),
    LogLineLimitChanged(String),
    LogRetentionChanged(LogKind, LogRetention),
    LogRetentionDaysChanged(LogKind, String),
    NotificationThresholdChanged(NotificationThreshold),
    NotificationMinutesChanged(String),
    EditCustomDuration(DurationField),
    ToggleDurationMenu(DurationField),
    CloseDurationMenu,
    RepositoryChanged(String),
    RepositoryBlurred,
    TokenChanged(String),
    TokenFocused,
    TokenBlurred,
    PathChanged(String),
    BranchChanged(String),
    BranchBlurred,
    FlakeDirectoryChanged(String),
    InputFocused,
    LoadRemoteBranches,
    OpenBranchRemoval,
    ToggleBranchRemoval(String),
    RemoveBranches,
    Cancel,
    BackdropPressed,
    Save,
}

pub enum Action {
    None,
    Close,
    LookupBranches(Option<RemoteQuery>),
    PreviewLanguage(LanguagePreference),
    FocusDuration(DurationField),
    Save(Config),
    RemoveBranches {
        repository: String,
        path: PathBuf,
        names: Vec<String>,
    },
}

pub struct BranchLookup {
    pub repository: String,
    pub path: PathBuf,
    pub token: String,
    pub check_local: bool,
    pub remote: Option<RemoteQuery>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RemoteQuery {
    Head,
    Branches,
}

enum Lookup<T, Query = ()> {
    Pending,
    Running {
        id: u64,
        query: Query,
        _handle: Handle,
    },
    Finished(T),
}

impl<T, Query> Lookup<T, Query> {
    fn finish(&mut self, id: u64, result: T) -> bool {
        if !matches!(self, Self::Running { id: current, .. } if *current == id) {
            return false;
        }
        *self = Self::Finished(result);
        true
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Section {
    General,
    Repository,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum LogKind {
    Regular,
    Empty,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DurationField {
    Retention(LogKind),
    Notifications,
}

impl DurationField {
    pub fn input_id(self) -> &'static str {
        match self {
            Self::Retention(LogKind::Regular) => "log-retention-days",
            Self::Retention(LogKind::Empty) => "empty-log-retention-days",
            Self::Notifications => "notification-minutes",
        }
    }
}

pub struct State {
    section: Section,
    original: Box<Config>,
    draft: Config,
    log_line_limit_input: String,
    log_retention_days_input: String,
    empty_log_retention_days_input: String,
    notification_minutes_input: String,
    duration_menu: Option<DurationField>,
    error: Option<SaveError>,
    saving: bool,
    git_available: bool,
    repository: Result<String, RepositoryUrlError>,
    repository_error: Option<RepositoryUrlError>,
    token_focused: bool,
    token_invalid: bool,
    branch_invalid: bool,
    show_access_errors: bool,
    local: Lookup<Option<Vec<Branch>>>,
    removal: Option<branch_removal::Dialog>,
    remote: Lookup<Result<RemoteRefs, RemoteBranchesError>, RemoteQuery>,
    remote_access_confirmed: bool,
    branch_names: Vec<String>,
    auto_branch: bool,
    save_after_lookup: bool,
}

impl State {
    pub fn new(
        section: Section,
        config: Option<&Config>,
        home: Option<&Path>,
        git_available: bool,
    ) -> Self {
        let mut draft = config.cloned().unwrap_or_default();
        if section == Section::Repository {
            draft.path = display_repo_path(&draft.path, home).into_owned();
        }
        Self {
            section,
            original: Box::new(draft.clone()),
            repository: github_repository(draft.repository.trim()),
            repository_error: None,
            token_focused: false,
            token_invalid: false,
            branch_invalid: false,
            show_access_errors: false,
            log_line_limit_input: draft.log_line_limit.to_string(),
            log_retention_days_input: custom_retention_days(draft.log_retention).to_string(),
            empty_log_retention_days_input: custom_retention_days(draft.empty_log_retention)
                .to_string(),
            notification_minutes_input: draft
                .notification_threshold
                .minutes()
                .unwrap_or(NonZeroU32::MIN)
                .to_string(),
            duration_menu: None,
            draft,
            error: None,
            saving: false,
            git_available: git_available && section == Section::Repository,
            local: Lookup::Pending,
            removal: None,
            remote: Lookup::Pending,
            remote_access_confirmed: false,
            branch_names: Vec::new(),
            auto_branch: false,
            save_after_lookup: false,
        }
    }

    pub fn saving(&self) -> bool {
        self.saving
    }

    pub fn ui_scale(&self) -> u16 {
        self.draft.ui_scale
    }

    pub fn save_failed(&mut self, error: SaveError) {
        self.saving = false;
        match error {
            SaveError::Repository(error) => self.repository_error = Some(error),
            SaveError::Token => self.token_invalid = true,
            SaveError::Branch => self.branch_invalid = true,
            error => self.error = Some(error),
        }
    }

    fn has_changes(&self) -> bool {
        self.draft != *self.original
            || self.log_line_limit_invalid()
            || self.log_retention_invalid()
            || self.notification_minutes_invalid()
    }

    fn log_line_limit_invalid(&self) -> bool {
        parse_log_line_limit(&self.log_line_limit_input).is_none()
    }

    fn log_retention(&self, kind: LogKind) -> (LogRetention, &str) {
        match kind {
            LogKind::Regular => (self.draft.log_retention, &self.log_retention_days_input),
            LogKind::Empty => (
                self.draft.empty_log_retention,
                &self.empty_log_retention_days_input,
            ),
        }
    }

    fn log_retention_mut(&mut self, kind: LogKind) -> (&mut LogRetention, &mut String) {
        match kind {
            LogKind::Regular => (
                &mut self.draft.log_retention,
                &mut self.log_retention_days_input,
            ),
            LogKind::Empty => (
                &mut self.draft.empty_log_retention,
                &mut self.empty_log_retention_days_input,
            ),
        }
    }

    fn log_retention_invalid(&self) -> bool {
        [LogKind::Regular, LogKind::Empty].into_iter().any(|kind| {
            let (retention, input) = self.log_retention(kind);
            matches!(retention, LogRetention::Custom(_)) && input.parse::<NonZeroU32>().is_err()
        })
    }

    fn notification_minutes(&self) -> Option<NonZeroU32> {
        self.notification_minutes_input.parse().ok()
    }

    fn notification_minutes_invalid(&self) -> bool {
        matches!(
            self.draft.notification_threshold,
            NotificationThreshold::Custom(_)
        ) && self.notification_minutes().is_none()
    }

    fn can_save(&self, operation_idle: bool) -> bool {
        operation_idle
            && !self.saving
            && self.draft != *self.original
            && !self.log_line_limit_invalid()
            && !self.log_retention_invalid()
            && !self.notification_minutes_invalid()
    }

    fn can_dismiss_from_backdrop(&self) -> bool {
        !self.saving && !self.has_changes()
    }

    fn repository_validation_error(&self) -> Option<RepositoryUrlError> {
        if self.original.repository_path().is_some() || self.draft.requires_repository() {
            self.repository.as_ref().err().copied()
        } else {
            None
        }
    }

    fn needs_head(&self) -> bool {
        self.git_available
            && self
                .repository
                .as_deref()
                .is_ok_and(|repository| !same_repository(repository, &self.original.repository))
    }

    fn repository_access_changed(&self) -> bool {
        self.git_available
            && self.repository.is_ok()
            && (self.needs_head() || self.draft.token.trim() != self.original.token.trim())
    }

    fn check_repository_access(&self) -> Action {
        if self.repository_access_changed() && self.can_query_remote(RemoteQuery::Head) {
            Action::LookupBranches(Some(RemoteQuery::Head))
        } else {
            Action::None
        }
    }

    fn access_denied(&self) -> bool {
        matches!(
            self.remote,
            Lookup::Finished(Err(
                RemoteBranchesError::AccessDenied | RemoteBranchesError::Authentication
            ))
        )
    }

    fn access_feedback_visible(&self) -> bool {
        !self.token_focused || self.show_access_errors
    }

    fn repository_access_status(&self, i18n: &I18n) -> Option<(String, iced::Color)> {
        if !self.access_feedback_visible() {
            return None;
        }
        let (key, color) = match self.remote {
            Lookup::Running {
                query: RemoteQuery::Head,
                ..
            } => ("settings-repository-checking-hint", colors::INFO),
            Lookup::Finished(Err(RemoteBranchesError::AccessDenied)) => {
                let key = if self.draft.token.trim().is_empty() {
                    "settings-repository-unavailable-anonymous-hint"
                } else {
                    "settings-repository-unavailable-hint"
                };
                (key, colors::DANGER)
            }
            Lookup::Finished(Err(RemoteBranchesError::Network))
                if !self.remote_access_confirmed =>
            {
                ("settings-repository-network-hint", colors::WARNING)
            }
            Lookup::Finished(Err(RemoteBranchesError::TimedOut(timeout)))
                if !self.remote_access_confirmed =>
            {
                let mut args = FluentArgs::new();
                args.set("seconds", timeout.as_secs());
                return Some((
                    i18n.with_args("settings-repository-timeout-hint", &args),
                    colors::WARNING,
                ));
            }
            Lookup::Finished(Err(RemoteBranchesError::Unavailable))
                if !self.remote_access_confirmed =>
            {
                ("settings-repository-check-failed-hint", colors::WARNING)
            }
            _ => return None,
        };
        Some((i18n.text(key), color))
    }

    fn reset_remote_lookup(&mut self) {
        self.remote = Lookup::Pending;
        self.remote_access_confirmed = false;
        self.show_access_errors = false;
        self.update_branch_names();
    }

    fn can_query_remote(&self, query: RemoteQuery) -> bool {
        self.git_available
            && self.repository.is_ok()
            && valid_token(self.draft.token.trim())
            && match &self.remote {
                Lookup::Pending => true,
                Lookup::Running { query: running, .. } => {
                    query == RemoteQuery::Branches && *running == RemoteQuery::Head
                }
                Lookup::Finished(Ok(refs)) => {
                    query == RemoteQuery::Branches && refs.branches.is_none()
                }
                Lookup::Finished(Err(_)) => query == RemoteQuery::Branches,
            }
    }

    pub fn branch_lookup(&self, remote: Option<RemoteQuery>) -> Option<BranchLookup> {
        let repository = self.repository.as_ref().ok()?;
        let check_local = matches!(self.local, Lookup::Pending);
        let remote = remote.filter(|query| self.can_query_remote(*query));
        if !self.git_available || (!check_local && remote.is_none()) {
            return None;
        }
        Some(BranchLookup {
            repository: repository.clone(),
            path: self.draft.path.clone(),
            token: self.draft.token.trim().to_owned(),
            check_local,
            remote,
        })
    }

    pub fn local_branches_started(&mut self, id: u64, handle: Handle) {
        self.local = Lookup::Running {
            id,
            query: (),
            _handle: handle.abort_on_drop(),
        };
    }

    pub fn remote_lookup_started(&mut self, id: u64, query: RemoteQuery, handle: Handle) {
        self.remote = Lookup::Running {
            id,
            query,
            _handle: handle.abort_on_drop(),
        };
    }

    pub fn remote_branch_load_running(&self, id: u64) -> bool {
        matches!(self.remote, Lookup::Running { id: current, query: RemoteQuery::Branches, .. } if current == id)
    }

    pub fn open_branch_picker(&self) -> Task<Message> {
        if self.branch_names.is_empty() || self.saving || self.removal.is_some() {
            return Task::none();
        }
        iced::advanced::widget::operate(repository_input::OpenBranchPicker).discard()
    }

    pub fn local_branches_finished(&mut self, id: u64, branches: Option<Vec<Branch>>) {
        if self.local.finish(id, branches) {
            if let Some(dialog) = &mut self.removal {
                dialog.reconcile(&self.local, self.draft.branch.trim());
            }
            self.update_branch_names();
        }
    }

    pub fn refresh_local_branches(&mut self) {
        if !matches!(self.local, Lookup::Pending) {
            self.local = Lookup::Pending;
            self.update_branch_names();
        }
    }

    pub fn remote_lookup_finished(
        &mut self,
        id: u64,
        result: Result<RemoteRefs, RemoteBranchesError>,
        operation_idle: bool,
    ) -> Option<Config> {
        let succeeded = result.is_ok();
        if !self.remote.finish(id, result) {
            return None;
        }
        if succeeded || self.access_denied() {
            self.remote_access_confirmed = succeeded;
        }
        self.update_branch_names();
        if self.needs_head()
            && self.draft.branch.trim().is_empty()
            && let Lookup::Finished(Ok(remote)) = &self.remote
            && let Some(branch) = &remote.default_branch
        {
            self.draft.branch.clone_from(branch);
            if let Some(dialog) = &mut self.removal {
                dialog.reconcile(&self.local, branch);
            }
            self.branch_invalid = false;
            self.auto_branch = true;
        }
        (std::mem::take(&mut self.save_after_lookup)
            && self.can_save(operation_idle)
            && !self.access_denied())
        .then(|| self.start_save())
    }

    fn update_branch_names(&mut self) {
        let local = match &self.local {
            Lookup::Finished(Some(branches)) => branches.as_slice(),
            _ => &[],
        };
        let remote = match &self.remote {
            Lookup::Finished(Ok(remote)) => remote.branches.as_deref().unwrap_or_default(),
            _ => &[],
        };
        self.branch_names = git::branch_names(local, remote);
    }

    fn start_save(&mut self) -> Config {
        self.saving = true;
        self.draft.clone()
    }

    fn submit(&mut self, operation_idle: bool) -> Action {
        if !self.can_save(operation_idle) || self.save_after_lookup {
            return Action::None;
        }
        self.error = None;
        if self.section == Section::General {
            return Action::Save(self.start_save());
        }

        self.show_access_errors = true;
        if let Some(error) = self.repository_validation_error() {
            self.repository_error = Some(error);
            return Action::None;
        }
        self.token_invalid = !valid_token(self.draft.token.trim());
        if self.token_invalid {
            return Action::None;
        }
        if self.repository_access_changed() && !self.remote_access_confirmed {
            if matches!(self.remote, Lookup::Running { .. }) {
                self.save_after_lookup = true;
                return Action::None;
            }
            if matches!(self.remote, Lookup::Pending) || self.access_denied() {
                self.remote = Lookup::Pending;
                self.save_after_lookup = true;
                return Action::LookupBranches(Some(RemoteQuery::Head));
            }
        }
        Action::Save(self.start_save())
    }

    pub fn update(&mut self, message: Message, operation_idle: bool) -> Action {
        if self.saving {
            return Action::None;
        }
        if self.removal.is_some() {
            return self.update_branch_removal(message, operation_idle);
        }
        match message {
            Message::ToggleDurationMenu(field) => {
                self.duration_menu = (self.duration_menu != Some(field)).then_some(field);
                return Action::None;
            }
            Message::CloseDurationMenu => {
                self.duration_menu = None;
                return Action::None;
            }
            Message::OpenBranchRemoval => {
                if self.can_open_branch_removal(operation_idle) {
                    self.removal = Some(branch_removal::Dialog::default());
                    self.refresh_local_branches();
                    return Action::LookupBranches(None);
                }
                return Action::None;
            }
            Message::ToggleBranchRemoval(_) | Message::RemoveBranches => return Action::None,
            Message::Cancel => return Action::Close,
            Message::BackdropPressed => {
                return if self.can_dismiss_from_backdrop() {
                    Action::Close
                } else {
                    Action::None
                };
            }
            Message::InputFocused => return Action::LookupBranches(None),
            Message::RepositoryBlurred => {
                self.repository_error = self.repository_validation_error();
                return self.check_repository_access();
            }
            Message::TokenFocused => {
                self.token_focused = true;
                self.show_access_errors = false;
                return Action::LookupBranches(None);
            }
            Message::TokenBlurred => {
                self.token_focused = false;
                self.token_invalid = !valid_token(self.draft.token.trim());
                return self.check_repository_access();
            }
            Message::BranchBlurred => {
                self.branch_invalid =
                    self.repository.is_ok() && !valid_branch(self.draft.branch.trim());
                return Action::None;
            }
            Message::LoadRemoteBranches => {
                return Action::LookupBranches(Some(RemoteQuery::Branches));
            }
            Message::Save => return self.submit(operation_idle),
            _ => {}
        }

        self.error = None;
        self.save_after_lookup = false;
        match message {
            Message::LanguageChanged(value) => {
                self.draft.language = value;
                return Action::PreviewLanguage(value);
            }
            Message::ScaleChanged(value) => self.draft.ui_scale = value,
            Message::LogLineLimitChanged(value) => {
                if let Some(limit) = parse_log_line_limit(&value) {
                    self.draft.log_line_limit = limit;
                }
                self.log_line_limit_input = value;
            }
            Message::LogRetentionChanged(kind, retention) => {
                self.duration_menu = None;
                *self.log_retention_mut(kind).0 = retention;
            }
            Message::LogRetentionDaysChanged(kind, value) => {
                let (retention, input) = self.log_retention_mut(kind);
                if let Ok(days) = value.parse() {
                    *retention = LogRetention::Custom(days);
                }
                *input = value;
            }
            Message::NotificationThresholdChanged(value) => {
                self.duration_menu = None;
                self.draft.notification_threshold = value;
            }
            Message::NotificationMinutesChanged(value) => {
                self.notification_minutes_input = value;
                if let Some(minutes) = self.notification_minutes() {
                    self.draft.notification_threshold = NotificationThreshold::Custom(minutes);
                }
            }
            Message::EditCustomDuration(field) => {
                self.duration_menu = None;
                match field {
                    DurationField::Retention(kind) => {
                        let (retention, input) = self.log_retention_mut(kind);
                        if !matches!(retention, LogRetention::Custom(_)) {
                            let days = custom_retention_days(*retention);
                            *retention = LogRetention::Custom(days);
                            *input = days.to_string();
                        }
                    }
                    DurationField::Notifications => {
                        let threshold = &mut self.draft.notification_threshold;
                        if !matches!(threshold, NotificationThreshold::Custom(_)) {
                            let minutes = threshold.minutes().unwrap_or(NonZeroU32::MIN);
                            *threshold = NotificationThreshold::Custom(minutes);
                            self.notification_minutes_input = minutes.to_string();
                        }
                    }
                }
                return Action::FocusDuration(field);
            }
            Message::RepositoryChanged(value) => {
                let repository = github_repository(value.trim());
                if !same_repository(
                    self.repository.as_deref().unwrap_or_default(),
                    repository.as_deref().unwrap_or_default(),
                ) {
                    self.local = Lookup::Pending;
                    self.reset_remote_lookup();
                    if std::mem::take(&mut self.auto_branch) {
                        self.draft.branch.clear();
                    }
                }
                self.repository = repository;
                self.repository_error = None;
                self.draft.repository = value;
            }
            Message::TokenChanged(value) => {
                if value.trim() != self.draft.token.trim() {
                    self.reset_remote_lookup();
                }
                self.token_invalid = false;
                self.draft.token = value;
            }
            Message::PathChanged(value) => {
                self.draft.path = value.into();
                self.refresh_local_branches();
            }
            Message::BranchChanged(value) => {
                self.draft.branch = value;
                self.branch_invalid = false;
                self.auto_branch = false;
            }
            Message::FlakeDirectoryChanged(value) => self.draft.flake_directory = value.into(),
            Message::RepositoryBlurred
            | Message::TokenFocused
            | Message::TokenBlurred
            | Message::BranchBlurred
            | Message::InputFocused
            | Message::ToggleDurationMenu(_)
            | Message::CloseDurationMenu
            | Message::OpenBranchRemoval
            | Message::ToggleBranchRemoval(_)
            | Message::RemoveBranches
            | Message::LoadRemoteBranches
            | Message::Cancel
            | Message::BackdropPressed
            | Message::Save => unreachable!(),
        }
        Action::None
    }

    pub fn view<'a>(&'a self, i18n: &'a I18n, operation_idle: bool) -> Element<'a, Message> {
        if let Some(dialog) = &self.removal {
            return modal::dialog(
                move || dialog.view(i18n, &self.local, self.draft.branch.trim(), operation_idle),
                dialog
                    .can_dismiss_from_backdrop()
                    .then_some(Message::BackdropPressed),
            );
        }
        modal::dialog(
            move || self.panel(i18n, operation_idle),
            self.can_dismiss_from_backdrop()
                .then_some(Message::BackdropPressed),
        )
    }

    fn panel<'a>(&'a self, i18n: &'a I18n, operation_idle: bool) -> Element<'a, Message> {
        let editing = !self.saving;
        let submit =
            (self.can_save(operation_idle) && !self.save_after_lookup).then_some(Message::Save);
        let (title, form) = match self.section {
            Section::General => (
                "app-open-settings",
                self.general_form(i18n, editing, submit.clone()),
            ),
            Section::Repository => (
                "app-settings-menu-repository",
                self.repository_form(i18n, operation_idle, editing, submit.clone()),
            ),
        };

        let mut footer = Column::new().spacing(spacing::MD);
        if let Some(error) = self.error {
            footer = footer.push(text(error_text(i18n, error)).size(14).color(colors::DANGER));
        }
        if !operation_idle {
            footer = footer.push(
                text(i18n.text("settings-operation-in-progress"))
                    .size(14)
                    .color(colors::INFO),
            );
        }

        let save_label = if self.saving {
            "settings-saving"
        } else {
            "settings-save"
        };
        let save = button(text(i18n.text(save_label)))
            .padding([7, 12])
            .style(buttons::primary)
            .on_press_maybe(submit);
        let cancel = button(text(i18n.text("settings-cancel")))
            .padding([7, 12])
            .style(buttons::secondary)
            .on_press_maybe(editing.then_some(Message::Cancel));
        let header = row![
            text(i18n.text(title)).size(22),
            space().width(Fill),
            icon_button::close(i18n.text("app-close"), editing.then_some(Message::Cancel)),
        ]
        .align_y(Center)
        .spacing(spacing::LG);
        let footer = footer.push(row![cancel, space().width(Fill), save].spacing(spacing::LG));
        column![
            header,
            scrollable(form)
                .width(Fill)
                .height(Fill)
                .spacing(spacing::MD),
            footer,
        ]
        .spacing(spacing::XL)
        .into()
    }

    fn repository_form<'a>(
        &'a self,
        i18n: &'a I18n,
        operation_idle: bool,
        editing: bool,
        submit: Option<Message>,
    ) -> Column<'a, Message> {
        let on_focus = editing.then_some(Message::InputFocused);
        let repository_status = self
            .repository_error
            .map(|error| (i18n.text(repository_error_hint(error)), colors::DANGER))
            .or_else(|| self.repository_access_status(i18n));
        let repository = text_input(
            &i18n.text("settings-repository-placeholder"),
            &self.draft.repository,
        )
        .invalid(
            repository_status
                .as_ref()
                .is_some_and(|(_, color)| *color == colors::DANGER),
        )
        .on_input_maybe(editing.then_some(Message::RepositoryChanged))
        .on_submit_maybe(submit.clone());
        let mut repository = field(
            i18n.text("settings-repository"),
            RepositoryInput::new(repository, None)
                .on_blur(Message::RepositoryBlurred)
                .into_element(),
        );
        if let Some((message, color)) = repository_status {
            repository = repository.push(text(message).size(13).color(color));
        }
        let token_error = if self.token_invalid {
            Some("settings-token-invalid-hint")
        } else if self.access_feedback_visible()
            && matches!(
                self.remote,
                Lookup::Finished(Err(RemoteBranchesError::Authentication))
            )
        {
            Some("settings-token-rejected-hint")
        } else {
            None
        };
        let token = text_input("", &self.draft.token)
            .secure(true)
            .invalid(token_error.is_some())
            .on_input_maybe(editing.then_some(Message::TokenChanged))
            .on_submit_maybe(submit.clone());
        let token = field(
            i18n.text("settings-token"),
            RepositoryInput::new(token, editing.then_some(Message::TokenFocused))
                .on_blur(Message::TokenBlurred)
                .into_element(),
        )
        .push(
            text(i18n.text(token_error.unwrap_or("settings-token-hint")))
                .size(13)
                .color(if token_error.is_some() {
                    colors::DANGER
                } else {
                    colors::TEXT_MUTED
                }),
        );
        let mut path_args = FluentArgs::new();
        path_args.set("path", DEFAULT_REPO_PATH);
        let path = text_input(
            &i18n.with_args("settings-path-placeholder", &path_args),
            &self.draft.path.to_string_lossy(),
        )
        .on_input_maybe(editing.then_some(Message::PathChanged))
        .on_submit_maybe(submit.clone());
        let branch_editing = editing && self.repository.is_ok();
        let branch = text_input(
            &i18n.text("settings-branch-placeholder"),
            &self.draft.branch,
        )
        .invalid(self.branch_invalid)
        .on_input_maybe(branch_editing.then_some(Message::BranchChanged))
        .on_submit_maybe(submit.clone());
        let mut branch_input =
            RepositoryInput::new(branch, branch_editing.then_some(Message::InputFocused))
                .on_blur(Message::BranchBlurred);
        if branch_editing && self.git_available {
            branch_input =
                branch_input.branches(&self.draft.branch, &self.branch_names, self.auto_branch);
        }
        let load_branches_tooltip = match &self.remote {
            Lookup::Running {
                query: RemoteQuery::Branches,
                ..
            } => "settings-branch-loading-remote-tooltip",
            Lookup::Finished(Ok(refs)) if refs.branches.is_some() => {
                "settings-branch-loaded-remote-tooltip"
            }
            _ => "settings-branch-load-remote",
        };
        let load_branches = icon_button::view(
            icon::cloud_download(),
            i18n.text(load_branches_tooltip),
            (editing && self.can_query_remote(RemoteQuery::Branches))
                .then_some(Message::LoadRemoteBranches),
            buttons::secondary,
        );
        let remove_branches = icon_button::view(
            icon::trash(),
            i18n.text("settings-branch-removal-tooltip"),
            self.can_open_branch_removal(operation_idle)
                .then_some(Message::OpenBranchRemoval),
            buttons::secondary,
        );
        let mut branch = field(
            i18n.text("settings-branch"),
            row![branch_input.into_element(), remove_branches, load_branches]
                .align_y(Center)
                .spacing(spacing::SM),
        );
        let branch_status = match &self.remote {
            Lookup::Running {
                query: RemoteQuery::Branches,
                ..
            } => Some(("settings-branch-loading-remote", colors::INFO)),
            Lookup::Finished(Err(RemoteBranchesError::Network)) if self.remote_access_confirmed => {
                Some(("settings-branch-network-warning", colors::WARNING))
            }
            Lookup::Finished(Err(
                RemoteBranchesError::TimedOut(_) | RemoteBranchesError::Unavailable,
            )) if self.remote_access_confirmed => {
                Some(("settings-branch-unavailable-hint", colors::WARNING))
            }
            Lookup::Finished(Ok(remote))
                if self.needs_head()
                    && self.draft.branch.trim().is_empty()
                    && remote.default_branch.is_none() =>
            {
                Some(("settings-branch-head-unavailable", colors::TEXT_MUTED))
            }
            _ if matches!(self.local, Lookup::Running { .. }) => {
                Some(("settings-branch-loading-local", colors::INFO))
            }
            _ => None,
        };
        if self.branch_invalid {
            branch = branch.push(
                text(error_text(i18n, SaveError::Branch))
                    .size(13)
                    .color(colors::DANGER),
            );
        } else if let Some((key, color)) = branch_status {
            branch = branch.push(text(i18n.text(key)).size(13).color(color));
        }
        let flake_directory = text_input(
            &i18n.text("settings-flake-directory-placeholder"),
            &self.draft.flake_directory.to_string_lossy(),
        )
        .on_input_maybe(editing.then_some(Message::FlakeDirectoryChanged))
        .on_submit_maybe(submit.clone());

        column![
            repository,
            token,
            field(
                i18n.text("settings-path"),
                RepositoryInput::new(path, on_focus.clone()).into_element()
            )
            .push(
                text(i18n.text("settings-path-hint"))
                    .size(13)
                    .color(colors::TEXT_MUTED)
            ),
            branch,
            field(
                i18n.text("settings-flake-directory"),
                RepositoryInput::new(flake_directory, on_focus).into_element(),
            )
            .push(
                text(i18n.text("settings-flake-directory-hint"))
                    .size(13)
                    .color(colors::TEXT_MUTED)
            ),
        ]
        .spacing(spacing::XL)
    }
}

fn same_repository(first: &str, second: &str) -> bool {
    let first = first.strip_suffix(".git").unwrap_or(first);
    let second = second.strip_suffix(".git").unwrap_or(second);
    first.eq_ignore_ascii_case(second)
}

fn custom_retention_days(retention: LogRetention) -> NonZeroU32 {
    retention
        .days()
        .or_else(|| LogRetention::Year.days())
        .and_then(NonZeroU32::new)
        .unwrap_or(NonZeroU32::MIN)
}

fn parse_log_line_limit(input: &str) -> Option<NonZeroUsize> {
    input
        .trim()
        .parse()
        .ok()
        .filter(|&limit| limit >= MIN_LOG_LINE_LIMIT)
}

fn field<'a>(label: String, input: impl Into<Element<'a, Message>>) -> Column<'a, Message> {
    column![text(label).size(14), input.into()].spacing(spacing::SM)
}

fn repository_error_hint(error: RepositoryUrlError) -> &'static str {
    match error {
        RepositoryUrlError::InvalidUrl => "settings-repository-invalid-hint",
        RepositoryUrlError::RequiresHttps => "settings-repository-https-hint",
        RepositoryUrlError::InvalidDomain => "settings-repository-domain-hint",
        RepositoryUrlError::InvalidPath => "settings-repository-path-hint",
    }
}

fn error_text(i18n: &I18n, error: SaveError) -> String {
    match error {
        SaveError::Repository(error) => i18n.text(repository_error_hint(error)),
        SaveError::Token => i18n.text("settings-token-invalid-hint"),
        SaveError::Path => i18n.text("settings-error-path"),
        SaveError::Branch => i18n.text("settings-branch-invalid-hint"),
        SaveError::FlakeDirectory => i18n.text("settings-error-flake-directory"),
        SaveError::Write => {
            let mut args = FluentArgs::new();
            args.set("directory", format!("~/{CONFIG_DIRECTORY}"));
            i18n.with_args("settings-error-write", &args)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_line_limit_requires_a_changed_integer_at_or_above_the_minimum() {
        let mut state = State::new(Section::General, None, None, false);
        for value in ["10000", "0", "99", "100x", "", "-1"] {
            state.update(Message::LogLineLimitChanged(value.into()), true);
            assert!(matches!(state.update(Message::Save, true), Action::None));
        }

        state.update(Message::LogLineLimitChanged("100".into()), true);
        let Action::Save(config) = state.update(Message::Save, true) else {
            panic!("expected the new limit to be saved");
        };
        assert_eq!(config.log_line_limit.get(), 100);
    }

    #[test]
    fn custom_log_retention_starts_from_the_preset_and_requires_positive_days() {
        for (kind, key, default, default_days) in [
            (LogKind::Regular, "log_retention", LogRetention::Month, "30"),
            (
                LogKind::Empty,
                "empty_log_retention",
                LogRetention::Day,
                "1",
            ),
        ] {
            let mut state = State::new(Section::General, None, None, false);
            assert_eq!(state.log_retention(kind).0, default);
            let edit = Message::EditCustomDuration(DurationField::Retention(kind));
            state.update(edit.clone(), true);
            assert_eq!(state.log_retention(kind).1, default_days);
            for (preset, days) in [
                (LogRetention::Disabled, "1"),
                (LogRetention::Week, "7"),
                (LogRetention::Year, "365"),
                (LogRetention::Month, "30"),
                (LogRetention::Forever, "365"),
            ] {
                state.update(Message::LogRetentionChanged(kind, preset), true);
                state.update(edit.clone(), true);
                assert_eq!(
                    state.log_retention(kind),
                    (LogRetention::Custom(days.parse().unwrap()), days)
                );
            }
            assert!(state.can_save(true));
            for value in ["", "0", "7x", "-1", "4294967296"] {
                state.update(Message::LogRetentionDaysChanged(kind, value.into()), true);
                assert!(!state.can_dismiss_from_backdrop());
                assert!(matches!(state.update(Message::Save, true), Action::None));
            }
            state.update(Message::LogRetentionDaysChanged(kind, "12".into()), true);
            let Action::Save(config) = state.update(Message::Save, true) else {
                panic!("expected custom retention to be saved");
            };
            assert_eq!(
                serde_json::to_value(&config).unwrap()[key],
                serde_json::json!({"custom": 12}),
            );
            let state = State::new(Section::General, Some(&config), None, false);
            assert_eq!(state.log_retention(kind).1, "12");
            assert!(!state.can_save(true));
        }
    }

    #[test]
    fn custom_notification_threshold_starts_from_the_preset_and_saves_positive_values() {
        let mut state = State::new(Section::General, None, None, false);
        assert_eq!(
            state.draft.notification_threshold,
            NotificationThreshold::TenMinutes
        );
        let edit = Message::EditCustomDuration(DurationField::Notifications);
        state.update(edit.clone(), true);
        assert_eq!(state.notification_minutes_input, "10");
        for (preset, minutes) in [
            (NotificationThreshold::Never, "1"),
            (NotificationThreshold::TwentyMinutes, "20"),
            (NotificationThreshold::ThirtyMinutes, "30"),
            (NotificationThreshold::Hour, "60"),
        ] {
            state.update(Message::NotificationThresholdChanged(preset), true);
            state.update(edit.clone(), true);
            assert_eq!(state.notification_minutes_input, minutes);
            assert_eq!(
                state.draft.notification_threshold,
                NotificationThreshold::Custom(minutes.parse().unwrap())
            );
        }
        for value in ["", "0", "-1", "4294967296"] {
            state.update(Message::NotificationMinutesChanged(value.into()), true);
            assert!(state.notification_minutes_invalid());
            assert!(matches!(state.update(Message::Save, true), Action::None));
        }
        state.update(Message::NotificationMinutesChanged("25".into()), true);
        let Action::Save(config) = state.update(Message::Save, true) else {
            panic!("expected the custom threshold to be saved");
        };
        let saved = serde_json::to_value(config).unwrap();
        assert_eq!(
            saved["notification_threshold"],
            serde_json::json!({"custom": 25})
        );
        let config = serde_json::from_value(saved).unwrap();
        let reopened = State::new(Section::General, Some(&config), None, false);
        assert_eq!(reopened.notification_minutes_input, "25");
        assert!(!reopened.can_save(true));
    }

    #[test]
    fn saving_a_new_repository_only_requests_head() {
        let mut state = State::new(Section::Repository, None, None, true);
        state.update(
            Message::RepositoryChanged("https://github.com/example/repo".into()),
            true,
        );
        assert!(matches!(
            state.update(Message::Save, true),
            Action::LookupBranches(Some(RemoteQuery::Head))
        ));
        let (_, handle) = iced::Task::<()>::none().abortable();
        state.remote_lookup_started(1, RemoteQuery::Head, handle);
        assert!(matches!(
            state
                .branch_lookup(Some(RemoteQuery::Branches))
                .unwrap()
                .remote,
            Some(RemoteQuery::Branches)
        ));
        let draft = state
            .remote_lookup_finished(
                1,
                Ok(RemoteRefs {
                    branches: None,
                    default_branch: Some("main".to_owned()),
                }),
                true,
            )
            .unwrap();
        assert_eq!(draft.branch, "main");
        let lookup = state.branch_lookup(Some(RemoteQuery::Branches)).unwrap();
        assert!(matches!(lookup.remote, Some(RemoteQuery::Branches)));
    }
}
