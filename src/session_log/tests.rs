use super::*;
use crate::{command_runner::CommandRunner, config::Config, git};
use serde_json::{Value, json};
use tokio::{process::Command, runtime};

#[test]
fn records_explicit_remote_branch_lookup_but_not_head_lookup() -> io::Result<()> {
    let directory = tempfile::tempdir()?;
    let datetime = "2000-01-01T00:00:00Z".parse().unwrap();
    let log = SessionLog::start_in(directory.path().to_owned(), datetime, None)?;
    let sender = log.sender();
    let location = sender.location();
    let (journal_sender, _journal) = mpsc::channel(16);
    let runner = CommandRunner::new(journal_sender).with_session_log(Some(sender));
    runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            // This path is rejected before Git can make a network request.
            let invalid_repository = "./invalid-repository";
            assert!(matches!(
                git::remote_head(&runner, invalid_repository, "").await,
                Err(git::RemoteBranchesError::Unavailable)
            ));
            assert!(matches!(
                git::remote_branches(&runner, invalid_repository, "", None).await,
                Err(git::RemoteBranchesError::Unavailable)
            ));
        });
    log.finish();

    let history: Value = serde_json::from_slice(&fs::read(location.history_path.get().unwrap())?)?;
    assert_eq!(
        history["actions_history"],
        json!([{
            "action": "load_remote_branches",
            "failed": true,
            "failed_reason": "remote_branches_unavailable"
        }]),
    );
    Ok(())
}

#[test]
fn records_branch_deletions_and_marks_the_failed_command_output() -> io::Result<()> {
    let temporary = tempfile::tempdir()?;
    let repository = "https://github.com/example/config";
    let worktree = temporary.path().join("repo");
    fs::create_dir(&worktree)?;
    let git = |args: &[&str]| {
        let output = std::process::Command::new("git")
            .current_dir(&worktree)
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
    git(&["remote", "add", "origin", repository]);
    git(&["commit", "--allow-empty", "-m", "initial commit"]);
    git(&["branch", "merged"]);
    git(&["switch", "-c", "test"]);
    git(&["commit", "--allow-empty", "-m", "unmerged commit"]);
    git(&["switch", "main"]);

    let datetime = "2000-01-01T00:00:00Z".parse().unwrap();
    let log = SessionLog::start_in(temporary.path().join("logs"), datetime, None)?;
    let sender = log.sender();
    let location = sender.location();
    let (journal_sender, mut journal) = mpsc::channel(128);
    let runner = CommandRunner::new(journal_sender).with_session_log(Some(sender));
    runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            assert!(
                !git::remove_branches(&runner, Some(&worktree), repository, &["test".into()]).await
            );
            assert!(
                git::remove_branches(&runner, Some(&worktree), repository, &["merged".into()])
                    .await
            );
            assert!(!git::remove_branches(&runner, None, repository, &["test".into()]).await);
        });
    log.finish();

    let lines: Vec<_> = std::iter::from_fn(|| journal.try_recv().ok()).collect();
    let start = lines
        .iter()
        .position(|line| line.text == "$ git branch --delete -- test")
        .expect("failed deletion command");
    let end = start
        + 1
        + lines[start + 1..]
            .iter()
            .take_while(|line| !line.is_command)
            .count();
    assert!(end > start + 1);
    assert!(lines.iter().enumerate().all(|(index, line)| {
        line.failure.as_ref().is_some_and(CommandFailure::is_failed)
            == (start..end).contains(&index)
    }));
    let history: Value = serde_json::from_slice(&fs::read(location.history_path.get().unwrap())?)?;
    assert_eq!(
        history["actions_history"],
        json!([
            { "action": "remove_branches", "failed": true, "log_lines": [{"start": start + 1, "end": end}] },
            { "action": "remove_branches" },
            { "action": "remove_branches", "failed": true, "failed_reason": "repository_path_error" },
        ]),
    );
    Ok(())
}

#[test]
fn saves_the_temporary_log_at_the_first_action() -> io::Result<()> {
    let temporary = tempfile::tempdir()?;
    let directory = temporary.path().join("logs");
    let datetime = "2000-01-01T00:00:00Z".parse().unwrap();
    let runtime = runtime::Builder::new_current_thread().build()?;

    let anonymous_log = || tempfile::tempfile_in(temporary.path());
    let idle = SessionLog::start_in(directory.clone(), datetime, Some(anonymous_log()?))?;
    runtime.block_on(idle.sender().line("idle output".into(), None));
    idle.finish();
    assert!(temporary.path().read_dir()?.next().is_none());

    let active = SessionLog::start_in(directory.clone(), datetime, Some(anonymous_log()?))?;
    let sender = active.sender();
    let location = sender.location();
    runtime.block_on(async {
        sender
            .line("startup output\nrepository status".into(), None)
            .await;
        let command = CommandLog::default();
        sender.line("$ check".into(), Some(command.clone())).await;
        assert!(!directory.exists());
        assert!(archive::list(Some(&location))?.is_empty());

        let id = sender.start_action(Action::Build).await.unwrap();
        sender.line("error".into(), Some(command.clone())).await;
        sender
            .fail_actions(vec![id], Some(command), FailureReason::CommandFailed)
            .await;
        assert!(location.history_path.get().unwrap().is_file());
        assert!(archive::list(Some(&location))?.is_empty());
        Ok::<(), io::Error>(())
    })?;
    active.finish();

    let history_path = location.history_path.get().unwrap();
    assert_eq!(
        fs::read_to_string(history_path.with_extension("log"))?,
        "startup output\nrepository status\n$ check\nerror\n",
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(history_path)?)?,
        json!({
            "datetime": datetime,
            "actions_history": [{
                "action": "build",
                "failed": true,
                "log_lines": [{"start": 3, "end": 4}]
            }]
        }),
    );
    Ok(())
}

#[test]
fn keeps_redacted_logs_and_ordered_actions_when_the_journal_closes() -> io::Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path();
    let datetime = "2000-01-01T00:00:00Z".parse().unwrap();
    let first = SessionLog::start_in(path.to_owned(), datetime, None)?;
    let second = SessionLog::start_in(path.to_owned(), datetime, None)?;
    let (sender, mut journal) = mpsc::channel(16);
    let runner = CommandRunner::new(sender)
        .with_session_log(Some(first.sender()))
        .with_secret("test-secret".into());
    let invalid_parent = path.join("file");
    fs::write(&invalid_parent, "")?;
    let config = Config {
        path: invalid_parent.join("repo"),
        ..Config::default()
    };
    runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            let first_build = runner.start_action(Action::Build).await;
            let first_command = runner.trace_command();
            let mut command = Command::new("printf");
            command.args(["%s\n", "test-secret"]);
            first_command.log_command(&command).await;
            first_command.log_output_line(b"test-secret").await;
            assert!(journal.recv().await.unwrap().is_command);
            assert_eq!(journal.recv().await.unwrap().text, "***");

            runner.log_output_line(b"interleaved\nother line").await;
            first_command
                .log_output_line(b"failed output\nmore failed output")
                .await;
            let boot = runner.start_action(Action::Boot).await;
            let activate = runner.start_action(Action::Activate).await;
            runner
                .fail_actions(
                    [boot, activate],
                    None,
                    FailureReason::BuildHistoryWriteFailed,
                )
                .await;
            drop(journal);
            let _ = runner
                .track_action(
                    Action::Rollback,
                    |_| async { Err::<(), _>(()) },
                    |result| result.is_err().then_some(FailureReason::RebuildFailed),
                )
                .await;
            runner.start_action(Action::Build).await;
            runner
                .fail_actions(
                    [first_build],
                    first_command.command_log(),
                    FailureReason::CommandFailed,
                )
                .await;
            runner.log_output_line(b"another build").await;
            let missing = path.join("missing-command");
            let error = runner
                .track_action(
                    Action::Estimate,
                    |runner| async move { runner.output(&mut Command::new(missing)).await },
                    |result| result.is_err().then_some(FailureReason::CommandNotFound),
                )
                .await
                .unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::NotFound);
            let output = runner
                .track_action(
                    Action::Clean,
                    |runner| async move {
                        let mut command = Command::new("sh");
                        command.args(["-c", "printf 'cleanup failed\\n' >&2; exit 1"]);
                        runner.output(&mut command).await.unwrap()
                    },
                    |output| (!output.status.success()).then_some(FailureReason::CommandFailed),
                )
                .await;
            assert_eq!(output.status.code(), Some(1));
            assert!(matches!(
                git::download(&runner, &config).await,
                Err(git::Error::Path)
            ));
        });
    first.finish();
    second.finish();

    let mut logs = Vec::new();
    for entry in path.read_dir()? {
        let path = entry?.path();
        if path.extension().is_some_and(|ext| ext == "log") {
            let log = fs::read_to_string(&path)?;
            let history: Value = serde_json::from_slice(&fs::read(path.with_extension("json"))?)?;
            let datetime = history["datetime"].as_str().unwrap();
            assert!(datetime.ends_with('Z'));
            let timestamp = datetime
                .parse::<DateTime<Utc>>()
                .unwrap()
                .with_timezone(&Local)
                .format("%Y-%m-%d_%H-%M-%S%.3f");
            assert!(
                path.file_name()
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .starts_with(&format!("{timestamp}-"))
            );
            if log.is_empty() {
                assert_eq!(
                    history,
                    json!({ "datetime": datetime, "actions_history": [] })
                );
            } else {
                assert!(log.starts_with("$ printf "));
                assert!(log.contains("\n***\ninterleaved\nother line\nfailed output\nmore failed output\nanother build\n"));
                assert_eq!(log.lines().count(), 11);
                assert!(log.ends_with("\ncleanup failed\n"));
                assert!(!log.contains("test-secret"));
                assert_eq!(
                    history,
                    json!({
                        "datetime": datetime,
                        "actions_history": [
                            {
                                "action": "build", "failed": true,
                                "log_lines": [{ "start": 1, "end": 2 }, { "start": 5, "end": 6 }]
                            },
                            {
                                "action": "boot", "failed": true,
                                "failed_reason": "build_history_write_failed"
                            },
                            {
                                "action": "activate", "failed": true,
                                "failed_reason": "build_history_write_failed"
                            },
                            {
                                "action": "rollback", "failed": true,
                                "failed_reason": "rebuild_failed"
                            },
                            { "action": "build" },
                            {
                                "action": "estimate", "failed": true,
                                "log_lines": [{ "start": 8, "end": 9 }]
                            },
                            {
                                "action": "clean", "failed": true,
                                "log_lines": [{ "start": 10, "end": 11 }]
                            },
                            {
                                "action": "download", "failed": true,
                                "failed_reason": "repository_path_error"
                            }
                        ]
                    }),
                );
            }
            logs.push(log);
        }
    }
    assert_eq!(logs.len(), 2);
    assert_eq!(logs.iter().filter(|log| log.is_empty()).count(), 1);
    Ok(())
}
