use std::{
    num::NonZeroU32,
    path::{Path, PathBuf},
};

use crate::{
    config::{
        Config, LogRetention, NotificationThreshold, RepositoryUrlError, SaveError,
        display_repo_path, github_repository, valid_branch, valid_token,
    },
    git::{Branch, RemoteBranchesError, RemoteRefs},
    i18n::LanguagePreference,
};

mod branch_lookup;
mod branch_removal;
mod general;
mod repository;
mod repository_input;
#[cfg(test)]
mod tests;
mod view;

use branch_lookup::Lookup;
use general::custom_retention_days;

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
        self.draft != *self.original || self.general_inputs_invalid()
    }

    fn can_save(&self, operation_idle: bool) -> bool {
        operation_idle
            && !self.saving
            && self.draft != *self.original
            && !self.general_inputs_invalid()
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
        let mut action = Action::None;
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
            Message::LanguageChanged(value) => {
                self.draft.language = value;
                action = Action::PreviewLanguage(value);
            }
            Message::ScaleChanged(value) => self.draft.ui_scale = value,
            Message::LogLineLimitChanged(value) => self.change_log_line_limit(value),
            Message::LogRetentionChanged(kind, retention) => {
                self.change_log_retention(kind, retention)
            }
            Message::LogRetentionDaysChanged(kind, value) => {
                self.change_log_retention_days(kind, value)
            }
            Message::NotificationThresholdChanged(value) => {
                self.duration_menu = None;
                self.draft.notification_threshold = value;
            }
            Message::NotificationMinutesChanged(value) => self.change_notification_minutes(value),
            Message::EditCustomDuration(field) => {
                self.edit_custom_duration(field);
                action = Action::FocusDuration(field);
            }
            Message::RepositoryChanged(value) => self.change_repository(value),
            Message::TokenChanged(value) => self.change_token(value),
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
        }

        // only edits invalidate a pending save or a previous save error
        self.error = None;
        self.save_after_lookup = false;
        action
    }
}
