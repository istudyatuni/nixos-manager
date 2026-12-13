use iced::{Task, task::Handle};

use crate::{
    config::{Config, github_repository, valid_token},
    git::{self, Branch, RemoteBranchesError, RemoteRefs},
};

use super::{Action, BranchLookup, Message, RemoteQuery, State, repository_input};

pub(super) enum Lookup<T, Query = ()> {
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

impl State {
    pub(super) fn change_repository(&mut self, value: String) {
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

    pub(super) fn change_token(&mut self, value: String) {
        if value.trim() != self.draft.token.trim() {
            self.reset_remote_lookup();
        }
        self.token_invalid = false;
        self.draft.token = value;
    }

    pub(super) fn needs_head(&self) -> bool {
        self.git_available
            && self
                .repository
                .as_deref()
                .is_ok_and(|repository| !same_repository(repository, &self.original.repository))
    }

    pub(super) fn repository_access_changed(&self) -> bool {
        self.git_available
            && self.repository.is_ok()
            && (self.needs_head() || self.draft.token.trim() != self.original.token.trim())
    }

    pub(super) fn check_repository_access(&self) -> Action {
        if self.repository_access_changed() && self.can_query_remote(RemoteQuery::Head) {
            Action::LookupBranches(Some(RemoteQuery::Head))
        } else {
            Action::None
        }
    }

    pub(super) fn access_denied(&self) -> bool {
        matches!(
            self.remote,
            Lookup::Finished(Err(
                RemoteBranchesError::AccessDenied | RemoteBranchesError::Authentication
            ))
        )
    }

    fn reset_remote_lookup(&mut self) {
        self.remote = Lookup::Pending;
        self.remote_access_confirmed = false;
        self.show_access_errors = false;
        self.update_branch_names();
    }

    pub(super) fn can_query_remote(&self, query: RemoteQuery) -> bool {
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
}

fn same_repository(first: &str, second: &str) -> bool {
    let first = first.strip_suffix(".git").unwrap_or(first);
    let second = second.strip_suffix(".git").unwrap_or(second);
    first.eq_ignore_ascii_case(second)
}
