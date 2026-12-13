use fluent_bundle::FluentArgs;
use iced::{
    Center, Element,
    widget::{Column, column, row, text},
};

use crate::{
    config::{DEFAULT_REPO_PATH, SaveError},
    git::RemoteBranchesError,
    i18n::I18n,
    ui::{
        components::{icon, icon_button, text_input::text_input},
        style::{buttons, colors, spacing},
    },
};

use super::{
    Lookup, Message, RemoteQuery, State, repository_input::RepositoryInput, view::error_text,
};

impl State {
    pub(super) fn repository_form<'a>(
        &'a self,
        i18n: &'a I18n,
        operation_idle: bool,
        editing: bool,
        submit: Option<Message>,
    ) -> Column<'a, Message> {
        let on_focus = editing.then_some(Message::InputFocused);
        let mut path_args = FluentArgs::new();
        path_args.set("path", DEFAULT_REPO_PATH);
        let path = text_input(
            &i18n.with_args("settings-path-placeholder", &path_args),
            &self.draft.path.to_string_lossy(),
        )
        .on_input_maybe(editing.then_some(Message::PathChanged))
        .on_submit_maybe(submit.clone());
        let flake_directory = text_input(
            &i18n.text("settings-flake-directory-placeholder"),
            &self.draft.flake_directory.to_string_lossy(),
        )
        .on_input_maybe(editing.then_some(Message::FlakeDirectoryChanged))
        .on_submit_maybe(submit.clone());

        column![
            self.repository_field(i18n, editing, submit.clone()),
            self.token_field(i18n, editing, submit.clone()),
            field(
                i18n.text("settings-path"),
                RepositoryInput::new(path, on_focus.clone()).into_element()
            )
            .push(
                text(i18n.text("settings-path-hint"))
                    .size(13)
                    .color(colors::TEXT_MUTED)
            ),
            self.branch_field(i18n, operation_idle, editing, submit),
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

    fn repository_field<'a>(
        &'a self,
        i18n: &'a I18n,
        editing: bool,
        submit: Option<Message>,
    ) -> Column<'a, Message> {
        let repository_status = self
            .repository_error
            .map(|error| {
                (
                    error_text(i18n, SaveError::Repository(error)),
                    colors::DANGER,
                )
            })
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
        .on_submit_maybe(submit);
        let mut repository = field(
            i18n.text("settings-repository"),
            RepositoryInput::new(repository, None)
                .on_blur(Message::RepositoryBlurred)
                .into_element(),
        );
        if let Some((message, color)) = repository_status {
            repository = repository.push(text(message).size(13).color(color));
        }
        repository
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

    fn token_field<'a>(
        &'a self,
        i18n: &'a I18n,
        editing: bool,
        submit: Option<Message>,
    ) -> Column<'a, Message> {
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
            .on_submit_maybe(submit);
        field(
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
        )
    }

    fn branch_field<'a>(
        &'a self,
        i18n: &'a I18n,
        operation_idle: bool,
        editing: bool,
        submit: Option<Message>,
    ) -> Column<'a, Message> {
        let branch_editing = editing && self.repository.is_ok();
        let branch = text_input(
            &i18n.text("settings-branch-placeholder"),
            &self.draft.branch,
        )
        .invalid(self.branch_invalid)
        .on_input_maybe(branch_editing.then_some(Message::BranchChanged))
        .on_submit_maybe(submit);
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
        if self.branch_invalid {
            branch = branch.push(
                text(error_text(i18n, SaveError::Branch))
                    .size(13)
                    .color(colors::DANGER),
            );
        } else if let Some((key, color)) = self.branch_status() {
            branch = branch.push(text(i18n.text(key)).size(13).color(color));
        }
        branch
    }

    fn branch_status(&self) -> Option<(&'static str, iced::Color)> {
        match &self.remote {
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
        }
    }
}

fn field<'a>(label: String, input: impl Into<Element<'a, Message>>) -> Column<'a, Message> {
    column![text(label).size(14), input.into()].spacing(spacing::SM)
}
