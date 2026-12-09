use std::collections::BTreeSet;

use iced::{
    Center, Element, Fill,
    widget::{button, column, row, scrollable, space, text},
};

use crate::{
    git::Branch,
    i18n::I18n,
    ui::{
        components::{icon, icon_button},
        style::{buttons, colors, spacing},
    },
};

use super::{Action, Lookup, Message, State};

#[derive(Default)]
pub(super) struct Dialog {
    marked: BTreeSet<String>,
    running: bool,
    failed: bool,
}

impl State {
    pub fn removing_branches(&self) -> bool {
        self.removal.as_ref().is_some_and(|dialog| dialog.running)
    }

    pub(super) fn can_open_branch_removal(&self, operation_idle: bool) -> bool {
        operation_idle
            && self.git_available
            && self.repository.is_ok()
            && !self.saving
            && !self.save_after_lookup
    }

    pub(super) fn update_branch_removal(
        &mut self,
        message: Message,
        operation_idle: bool,
    ) -> Action {
        let Some(dialog) = &mut self.removal else {
            return Action::None;
        };
        if dialog.running {
            return Action::None;
        }
        let build_branch = self.draft.branch.trim();
        match message {
            Message::Cancel => self.removal = None,
            Message::BackdropPressed if dialog.can_dismiss_from_backdrop() => self.removal = None,
            Message::ToggleBranchRemoval(name) if removable(&self.local, &name, build_branch) => {
                if !dialog.marked.remove(&name) {
                    dialog.marked.insert(name);
                }
            }
            Message::RemoveBranches
                if dialog.can_submit(&self.local, build_branch, operation_idle) =>
            {
                let Ok(repository) = &self.repository else {
                    return Action::None;
                };
                dialog.running = true;
                dialog.failed = false;
                return Action::RemoveBranches {
                    repository: repository.clone(),
                    path: self.draft.path.clone(),
                    names: dialog.marked.iter().cloned().collect(),
                };
            }
            _ => {}
        }
        Action::None
    }

    pub fn branch_removal_finished(&mut self, success: bool) {
        if success {
            self.removal = None;
        } else if let Some(dialog) = &mut self.removal {
            dialog.running = false;
            dialog.failed = true;
        }
        self.refresh_local_branches();
    }
}

fn protected_reason(branch: &Branch, build_branch: &str) -> Option<&'static str> {
    if branch.name == build_branch {
        Some("settings-branch-selected-for-build")
    } else if branch.checked_out {
        Some("settings-branch-in-use")
    } else {
        None
    }
}

fn removable(local: &Lookup<Option<Vec<Branch>>>, name: &str, build_branch: &str) -> bool {
    matches!(local, Lookup::Finished(Some(branches)) if branches.iter().any(|branch| branch.name == name && protected_reason(branch, build_branch).is_none()))
}

impl Dialog {
    pub(super) fn can_dismiss_from_backdrop(&self) -> bool {
        !self.running && self.marked.is_empty()
    }

    fn can_submit(
        &self,
        local: &Lookup<Option<Vec<Branch>>>,
        build_branch: &str,
        operation_idle: bool,
    ) -> bool {
        operation_idle
            && !self.running
            && !self.marked.is_empty()
            && !self.marked.contains(build_branch)
            && matches!(local, Lookup::Finished(Some(_)))
    }

    pub(super) fn reconcile(&mut self, local: &Lookup<Option<Vec<Branch>>>, build_branch: &str) {
        self.marked
            .retain(|name| removable(local, name, build_branch));
    }

    pub(super) fn view<'a>(
        &'a self,
        i18n: &'a I18n,
        local: &'a Lookup<Option<Vec<Branch>>>,
        build_branch: &str,
        operation_idle: bool,
    ) -> Element<'a, Message> {
        let mut entries = column![].spacing(spacing::SM);
        match local {
            Lookup::Finished(Some(branches)) if !branches.is_empty() => {
                for branch in branches {
                    let marked = self.marked.contains(&branch.name);
                    let protected = protected_reason(branch, build_branch);
                    let label = protected.unwrap_or(if marked {
                        "settings-branch-unmark"
                    } else {
                        "settings-branch-mark"
                    });
                    let toggle = icon_button::view(
                        icon::trash(),
                        i18n.text(label),
                        (!self.running && protected.is_none())
                            .then(|| Message::ToggleBranchRemoval(branch.name.clone())),
                        if marked {
                            buttons::danger
                        } else {
                            buttons::secondary
                        },
                    );
                    entries = entries.push(
                        row![
                            text(&branch.name)
                                .width(Fill)
                                .wrapping(text::Wrapping::WordOrGlyph),
                            toggle,
                        ]
                        .align_y(Center)
                        .spacing(spacing::MD),
                    );
                }
            }
            Lookup::Finished(Some(_)) => {
                entries = entries.push(text(i18n.text("settings-branch-local-empty")))
            }
            Lookup::Finished(None) => {
                entries = entries
                    .push(text(i18n.text("settings-branch-local-failed")).color(colors::DANGER))
            }
            _ => entries = entries.push(text(i18n.text("settings-branch-loading-local"))),
        }

        let cancel = button(text(i18n.text("settings-branch-removal-cancel")))
            .style(buttons::secondary)
            .padding([7, 12])
            .on_press_maybe((!self.running).then_some(Message::Cancel));
        let delete = button(text(i18n.text(if self.running {
            "settings-branch-removing"
        } else {
            "settings-branch-remove"
        })))
        .style(buttons::danger)
        .padding([7, 12])
        .on_press_maybe(
            self.can_submit(local, build_branch, operation_idle)
                .then_some(Message::RemoveBranches),
        );
        column![
            text(i18n.text("settings-branch-removal-title")).size(22),
            scrollable(entries)
                .width(Fill)
                .height(Fill)
                .spacing(spacing::MD),
            self.failed
                .then(|| text(i18n.text("settings-branch-removal-failed"))
                    .size(14)
                    .color(colors::DANGER)),
            row![cancel, space().width(Fill), delete].spacing(spacing::LG),
        ]
        .spacing(spacing::LG)
        .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{command_runner::CommandRunner, config::Config, git};

    #[tokio::test]
    async fn only_marked_local_branches_are_deleted_even_if_a_worktree_changes() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path();
        let repo = "https://github.com/example/config";
        let git = |args: &[&str]| {
            let output = std::process::Command::new("git")
                .current_dir(path)
                .args([
                    "-c",
                    "user.name=Test",
                    "-c",
                    "user.email=test@example.com",
                    "-c",
                    "commit.gpgSign=false",
                ])
                .args(args)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
        };
        git(&["init", "-b", "main"]);
        git(&["remote", "add", "origin", repo]);
        git(&["commit", "--allow-empty", "-m", "starting commit"]);
        git(&["branch", "remote-only"]);
        let runner = CommandRunner::new(tokio::sync::mpsc::channel(128).0);
        let remote = git::read_branches(&runner, path).await.unwrap();
        git(&["branch", "-m", "remote-only", "old"]);
        git(&["branch", "other"]);
        git(&["update-ref", "refs/remotes/origin/old", "HEAD"]);
        let mut state = State::new(
            super::super::Section::Repository,
            Some(&Config {
                path: path.into(),
                repository: repo.into(),
                branch: "main".into(),
                ..Config::default()
            }),
            None,
            true,
        );
        state.remote = Lookup::Finished(Ok(git::RemoteRefs {
            branches: Some(remote),
            default_branch: None,
        }));
        let branches = git::read_branches(&runner, path).await.unwrap();
        let open = |state: &mut State| {
            assert!(matches!(
                state.update(Message::OpenBranchRemoval, true),
                Action::LookupBranches(None)
            ));
            let (_, handle) = iced::Task::<()>::none().abortable();
            state.local_branches_started(1, handle);
            state.local_branches_finished(1, Some(branches.clone()));
        };
        let toggle = |state: &mut State, name: &str| {
            state.update(Message::ToggleBranchRemoval(name.into()), true);
        };
        open(&mut state);
        toggle(&mut state, "old");
        state.update(Message::BackdropPressed, true);
        assert!(state.removal.as_ref().unwrap().marked.contains("old"));
        toggle(&mut state, "old");
        state.update(Message::BackdropPressed, true);
        assert!(state.removal.is_none());

        open(&mut state);
        toggle(&mut state, "old");
        state.update(Message::Cancel, true);
        state.update(Message::BranchChanged(" old ".into()), true);
        open(&mut state);
        toggle(&mut state, "remote-only");
        toggle(&mut state, "main");
        toggle(&mut state, "old");
        assert!(matches!(
            state.update(Message::RemoveBranches, true),
            Action::None
        ));

        state.update(Message::Cancel, true);
        state.update(Message::BranchChanged("main".into()), true);
        open(&mut state);
        toggle(&mut state, "old");
        toggle(&mut state, "other");
        let Action::RemoveBranches {
            repository,
            path,
            names,
        } = state.update(Message::RemoveBranches, true)
        else {
            panic!("expected a local deletion");
        };
        assert_eq!(names, ["old", "other"]);
        assert!(state.removing_branches());
        assert!(matches!(state.update(Message::Cancel, true), Action::None));
        git(&["worktree", "add", "linked", "other"]);
        assert!(!git::remove_branches(&runner, Some(&path), &repository, &names).await);
        git(&["show-ref", "--verify", "refs/remotes/origin/old"]);
        state.branch_removal_finished(false);
        let (_, handle) = iced::Task::<()>::none().abortable();
        state.local_branches_started(2, handle);
        let remaining = git::read_branches(&runner, &path).await.unwrap();
        assert_eq!(git::branch_names(&remaining, &[]), ["main", "other"]);
        assert!(remaining.iter().all(|branch| branch.checked_out));
        state.local_branches_finished(2, Some(remaining));
        assert!(matches!(
            state.update(Message::RemoveBranches, true),
            Action::None
        ));
        assert_eq!(state.branch_names, ["main", "other", "remote-only"]);
    }
}
