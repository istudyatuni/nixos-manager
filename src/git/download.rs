use std::{io, path::Path};

use tempfile::{Builder, TempDir};
use tokio::fs;

use crate::{
    command_runner::CommandRunner,
    config::Config,
    session_log::{Action, FailureReason},
};

use super::{
    Error,
    command::{command, run},
    remote::{matching_remote, network_command},
    worktree::{
        WorkingCopy, check_worktree, commit_id, current_branch, require_clean, revision,
        tracking_ref,
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DownloadChange {
    Updated,
    Unchanged,
}

pub async fn download(
    runner: &CommandRunner,
    config: &Config,
) -> Result<(WorkingCopy, DownloadChange), Error> {
    let download = |runner: CommandRunner| async move {
        let tracking_ref = tracking_ref(&config.branch);

        let (head, change) = match fs::symlink_metadata(&config.path).await {
            Ok(_) => synchronize(&runner, config, &tracking_ref).await?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => (
                clone(&runner, config, &tracking_ref).await?,
                DownloadChange::Updated,
            ),
            Err(_) => return Err(Error::Path),
        };
        let commit = commit_id(&head);
        let working_copy = WorkingCopy {
            branch: Some(config.branch.clone()),
            commit: Some(commit.clone()),
            selected_commit: Some(commit),
            has_local_changes: false,
            matches_revision: true,
        };
        Ok((working_copy, change))
    };
    runner
        .track_action(Action::Download, download, |result| {
            result.as_ref().err().map(download_failure_reason)
        })
        .await
}

fn download_failure_reason(error: &Error) -> FailureReason {
    match error {
        Error::Unavailable => FailureReason::CommandNotFound,
        Error::Path => FailureReason::RepositoryPathError,
        Error::NotRepository => FailureReason::NotRepository,
        Error::Origin => FailureReason::InvalidRepositoryOrigin,
        Error::LocalChanges => FailureReason::RepositoryHasLocalChanges,
        Error::Revision => FailureReason::RepositoryRevisionMismatch,
        Error::Inspect(_) | Error::Clone(_) | Error::Fetch(_) | Error::Checkout(_) => {
            FailureReason::CommandFailed
        }
    }
}

async fn clone(
    runner: &CommandRunner,
    config: &Config,
    tracking_ref: &str,
) -> Result<Vec<u8>, Error> {
    let parent = config.path.parent().ok_or(Error::Path)?.to_owned();
    fs::create_dir_all(&parent).await.map_err(|_| Error::Path)?;
    let staging = tokio::task::spawn_blocking(move || {
        Builder::new().prefix(".nixos-manager-").tempdir_in(parent)
    })
    .await
    .map_err(|_| Error::Path)?
    .map_err(|_| Error::Path)?;
    let result = clone_in(runner, config, tracking_ref, &staging).await;
    let _ = tokio::task::spawn_blocking(move || drop(staging)).await;
    result
}

async fn clone_in(
    runner: &CommandRunner,
    config: &Config,
    tracking_ref: &str,
    staging: &TempDir,
) -> Result<Vec<u8>, Error> {
    let resolved = run(
        runner,
        command().current_dir(staging.path()).args([
            "ls-remote",
            "--get-url",
            "--",
            &config.repository,
        ]),
        Error::Clone,
    )
    .await?;
    let remote = matching_remote(&resolved, &config.repository)?;
    let mut git = network_command(staging.path(), &config.repository, &config.token, remote)?;
    git.args([
        "clone",
        "--progress",
        "--no-checkout",
        "--no-single-branch",
        "--no-tags",
        "--origin",
        "origin",
        "--branch",
        &config.branch,
        "--",
        &config.repository,
    ])
    .arg(staging.path());
    run(runner, &mut git, Error::Clone).await?;

    check_worktree(runner, staging.path(), &config.repository).await?;
    let head = checkout(runner, staging.path(), config, tracking_ref).await?;

    // Publish the clone only after checkout succeeds. Renaming a directory cannot
    // overwrite another clone because that destination contains .git.
    match fs::symlink_metadata(&config.path).await {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            fs::rename(staging.path(), &config.path)
                .await
                .map_err(|_| Error::Path)?;
            Ok(head)
        }
        _ => Err(Error::Path),
    }
}

async fn synchronize(
    runner: &CommandRunner,
    config: &Config,
    tracking_ref: &str,
) -> Result<(Vec<u8>, DownloadChange), Error> {
    let remote = check_worktree(runner, &config.path, &config.repository).await?;
    require_clean(runner, &config.path).await?;

    let mut git = network_command(&config.path, &config.repository, &config.token, &remote)?;
    run(
        runner,
        git.args([
            "fetch",
            "--progress",
            "--force",
            "--no-tags",
            "--prune",
            "--no-prune-tags",
            "--no-recurse-submodules",
            "--no-auto-maintenance",
            "--refmap=",
            "origin",
            "refs/heads/*:refs/remotes/origin/*",
        ]),
        Error::Fetch,
    )
    .await?;

    synchronize_checkout(runner, config, tracking_ref).await
}

async fn synchronize_checkout(
    runner: &CommandRunner,
    config: &Config,
    tracking_ref: &str,
) -> Result<(Vec<u8>, DownloadChange), Error> {
    require_clean(runner, &config.path).await?;
    let comparison = runner.without_failure_tracking();
    let previous_head = if current_branch(&comparison, &config.path)
        .await
        .ok()
        .as_deref()
        == Some(config.branch.as_bytes())
    {
        revision(&comparison, &config.path, "HEAD").await.ok()
    } else {
        None
    };
    let head = checkout(runner, &config.path, config, tracking_ref).await?;
    let change = if previous_head.as_ref() == Some(&head) {
        DownloadChange::Unchanged
    } else {
        DownloadChange::Updated
    };
    Ok((head, change))
}

async fn checkout(
    runner: &CommandRunner,
    path: &Path,
    config: &Config,
    tracking_ref: &str,
) -> Result<Vec<u8>, Error> {
    let expected = revision(runner, path, tracking_ref).await?;
    run(
        runner,
        command().current_dir(path).args([
            "checkout",
            "--no-overwrite-ignore",
            "--no-recurse-submodules",
            "-B",
            &config.branch,
            tracking_ref,
            "--",
        ]),
        Error::Checkout,
    )
    .await?;

    if current_branch(runner, path).await? != config.branch.as_bytes()
        || revision(runner, path, "HEAD").await? != expected
        || revision(runner, path, tracking_ref).await? != expected
    {
        return Err(Error::Revision);
    }
    Ok(expected)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn unchanged_requires_the_same_checked_out_branch_and_commit() {
        let directory = tempfile::tempdir().unwrap();
        let config = Config {
            path: directory.path().into(),
            branch: "main".into(),
            ..Config::default()
        };
        let runner = CommandRunner::new(tokio::sync::mpsc::channel(1).0);
        let git = async |args: &[&str]| {
            run(
                &runner,
                command()
                    .current_dir(&config.path)
                    .env("GIT_CONFIG_GLOBAL", "/dev/null")
                    .env("GIT_CONFIG_NOSYSTEM", "1")
                    .args(["-c", "user.name=Test", "-c", "user.email=test@example.org"])
                    .args(args),
                Error::Inspect,
            )
            .await
            .unwrap();
        };
        let tracking = tracking_ref(&config.branch);
        git(&["init", "-b", "main"]).await;
        git(&["commit", "--allow-empty", "-m", "first"]).await;
        git(&["checkout", "-b", "other"]).await;
        git(&["commit", "--allow-empty", "-m", "second"]).await;
        git(&["update-ref", &tracking, "HEAD"]).await;

        let sync = async || {
            synchronize_checkout(&runner, &config, &tracking)
                .await
                .unwrap()
                .1
        };
        // Switching branches at the same commit is still an update.
        assert_eq!(sync().await, DownloadChange::Updated);
        assert_eq!(sync().await, DownloadChange::Unchanged);
        git(&["update-ref", &tracking, "HEAD^"]).await;
        assert_eq!(sync().await, DownloadChange::Updated);
        git(&["checkout", "--detach"]).await;
        assert_eq!(sync().await, DownloadChange::Updated);
        assert_eq!(sync().await, DownloadChange::Unchanged);
    }
}
