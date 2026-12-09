mod branches;
mod command;
mod download;
mod remote;
mod worktree;

use crate::session_log::FailureReason;

pub use branches::{
    Branch, RemoteBranchesError, RemoteRefs, branch_names, read_branches, remote_branches,
    remote_head, remove_branches,
};
pub use command::available;
pub use download::{DownloadChange, download};
pub use remote::{CREDENTIAL_HELPER_FLAG, write_credential};
pub use worktree::{WorkingCopy, check_worktree, inspect};

#[derive(Clone, Debug)]
pub enum Error {
    Unavailable,
    Path,
    NotRepository,
    Origin,
    LocalChanges,
    Inspect(String),
    Clone(String),
    Fetch(String),
    Checkout(String),
    Revision,
}

impl Error {
    fn failure_reason(&self) -> FailureReason {
        match self {
            Self::Unavailable => FailureReason::CommandNotFound,
            Self::Path => FailureReason::RepositoryPathError,
            Self::NotRepository => FailureReason::NotRepository,
            Self::Origin => FailureReason::InvalidRepositoryOrigin,
            Self::LocalChanges => FailureReason::RepositoryHasLocalChanges,
            Self::Revision => FailureReason::RepositoryRevisionMismatch,
            Self::Inspect(_) | Self::Clone(_) | Self::Fetch(_) | Self::Checkout(_) => {
                FailureReason::CommandFailed
            }
        }
    }
}
