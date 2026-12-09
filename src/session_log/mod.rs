use std::{
    fs::{self, File},
    io::{self, BufWriter, Seek, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
};

use chrono::{DateTime, Local, Utc};
use rustix::fs::{FlockOperation, Mode, OFlags, flock, open};
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, oneshot};

use crate::config::{Config, LogRetention, prepare_json, state_directory};

pub mod archive;
pub mod retention;

fn directory() -> io::Result<PathBuf> {
    Ok(state_directory()?.join("logs"))
}

fn remove_session_if(history_path: &Path, should_remove: impl FnOnce() -> bool) -> io::Result<()> {
    let log_path = history_path.with_extension("log");
    let log = fs::symlink_metadata(&log_path).and_then(|metadata| {
        if !metadata.is_file() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        open(
            &log_path,
            OFlags::WRONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK,
            Mode::empty(),
        )
        .map_err(Into::into)
    });
    // Keep the session locked until both files are removed.
    let locked_log = match log {
        Ok(log) => {
            flock(&log, FlockOperation::NonBlockingLockExclusive)?;
            Some(log)
        }
        // A previous attempt may have removed the log before removing its metadata.
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    if should_remove() {
        if locked_log.is_some() {
            remove_if_present(&log_path)?;
        }
        remove_if_present(history_path)?;
    }
    Ok(())
}

fn remove_if_present(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Download,
    RemoveBranches,
    LoadRemoteBranches,
    Build,
    Activate,
    Rollback,
    RemoveBuildHistoryEntries,
    Boot,
    Estimate,
    Clean,
    Optimise,
    UpdateCache,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureReason {
    RepositoryPathError,
    NotRepository,
    InvalidRepositoryOrigin,
    InvalidBranchSelection,
    RemoteBranchesNetworkError,
    RemoteBranchesAccessDenied,
    RemoteBranchesAuthenticationFailed,
    RemoteBranchesUnavailable,
    RepositoryHasLocalChanges,
    RepositoryRevisionMismatch,
    BuildResultInvalid,
    BuildHistoryWriteFailed,
    BuildHistoryRemovalFailed,
    BuildHistorySelectionChanged,
    AuthorizationFailed,
    RebuildFailed,
    CacheMetadataPrepareFailed,
    CacheMetadataWriteFailed,
    CacheMetadataRemoveFailed,
    CacheVerificationSetupFailed,
    CacheConfigWriteFailed,
    CacheAccessDenied,
    CommandNotFound,
    CommandLaunchFailed,
    CommandWaitFailed,
    CommandTimedOut,
    CommandFailed,
}

enum Entry {
    Line(String, Option<CommandLog>),
    Action(Action, oneshot::Sender<ActionId>),
    FailedActions {
        ids: Vec<ActionId>,
        command: Option<CommandLog>,
        reason: FailureReason,
    },
    Finish,
}

#[derive(Clone, Copy)]
pub struct ActionId(usize);

#[derive(Clone, Default)]
pub struct CommandLog {
    ranges: Arc<Mutex<Vec<LineRange>>>,
    failure: CommandFailure,
}

#[derive(Clone, Default)]
pub struct CommandFailure(Arc<AtomicBool>);

impl CommandFailure {
    pub fn is_failed(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }

    fn mark_failed(&self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

#[derive(Clone, Copy, Deserialize, Serialize)]
struct LineRange {
    start: usize,
    end: usize,
}

impl CommandLog {
    pub fn failure(&self) -> CommandFailure {
        self.failure.clone()
    }

    pub fn mark_failed(&self) {
        self.failure.mark_failed();
    }

    fn append(&self, start: usize, end: usize) {
        let mut ranges = self.ranges.lock().unwrap();
        if let Some(last) = ranges.last_mut()
            && last.end + 1 == start
        {
            last.end = end;
        } else {
            ranges.push(LineRange { start, end });
        }
    }

    fn ranges(&self) -> Vec<LineRange> {
        self.ranges.lock().unwrap().clone()
    }
}

#[derive(Clone)]
pub struct LogSender {
    entries: mpsc::Sender<Entry>,
    location: Arc<SessionLocation>,
}

impl LogSender {
    pub fn location(&self) -> Arc<SessionLocation> {
        self.location.clone()
    }

    pub async fn line(&self, line: String, command: Option<CommandLog>) {
        let _ = self.entries.send(Entry::Line(line, command)).await;
    }

    pub async fn start_action(&self, action: Action) -> Option<ActionId> {
        let (started, id) = oneshot::channel();
        self.entries
            .send(Entry::Action(action, started))
            .await
            .ok()?;
        id.await.ok()
    }

    pub async fn fail_actions(
        &self,
        ids: Vec<ActionId>,
        command: Option<CommandLog>,
        reason: FailureReason,
    ) {
        if !ids.is_empty() {
            let _ = self
                .entries
                .send(Entry::FailedActions {
                    ids,
                    command,
                    reason,
                })
                .await;
        }
    }
}

pub struct SessionLocation {
    directory: PathBuf,
    history_path: OnceLock<PathBuf>,
}

impl SessionLocation {
    pub fn new(directory: PathBuf) -> Self {
        Self {
            directory,
            history_path: OnceLock::new(),
        }
    }
}

pub struct SessionLog {
    sender: LogSender,
    writer: JoinHandle<()>,
}

impl SessionLog {
    pub fn start(config: Option<&Config>) -> io::Result<Option<Self>> {
        if config.is_some_and(|config| config.log_retention == LogRetention::Disabled) {
            return Ok(None);
        }
        let temporary_log = config
            .is_some_and(|config| config.empty_log_retention == LogRetention::Disabled)
            .then(tempfile::tempfile)
            .transpose()?;
        Self::start_in(directory()?, Utc::now(), temporary_log).map(Some)
    }

    fn start_in(
        directory: PathBuf,
        datetime: DateTime<Utc>,
        temporary_log: Option<File>,
    ) -> io::Result<Self> {
        let location = Arc::new(SessionLocation::new(directory));
        let files = temporary_log
            .is_none()
            .then(|| Files::open(&location, History::new(datetime), None))
            .transpose()?;
        let (entries, mut receiver) = mpsc::channel(1024);
        let sender = LogSender {
            entries,
            location: location.clone(),
        };
        let writer = thread::Builder::new()
            .name("session-log".into())
            .spawn(move || {
                let files = match temporary_log {
                    Some(log) => Files::open_on_action(&location, datetime, log, &mut receiver),
                    None => Ok(files),
                };
                if let Err(error) = files.and_then(|files| match files {
                    Some(mut files) => files.write(receiver),
                    None => Ok(()),
                }) {
                    eprintln!("nixos-manager: could not write session log: {error}");
                }
            })?;
        Ok(Self { sender, writer })
    }

    pub fn sender(&self) -> LogSender {
        self.sender.clone()
    }

    pub fn finish(self) {
        let _ = self.sender.entries.blocking_send(Entry::Finish);
        let _ = self.writer.join();
    }
}

#[derive(Deserialize, Serialize)]
struct History {
    datetime: DateTime<Utc>,
    actions_history: Vec<ActionRecord>,
}

impl History {
    fn new(datetime: DateTime<Utc>) -> Self {
        Self {
            datetime,
            actions_history: Vec::new(),
        }
    }

    fn record(&mut self, action: Action) -> ActionId {
        let id = ActionId(self.actions_history.len());
        self.actions_history.push(ActionRecord {
            action,
            failed: false,
            log_lines: Vec::new(),
            failed_reason: None,
        });
        id
    }
}

#[derive(Deserialize, Serialize)]
struct ActionRecord {
    action: Action,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    failed: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    log_lines: Vec<LineRange>,
    #[serde(skip_serializing_if = "Option::is_none")]
    failed_reason: Option<FailureReason>,
}

struct LogOutput {
    file: BufWriter<File>,
    lines_written: usize,
}

impl LogOutput {
    fn write_line(&mut self, line: &str, command: Option<CommandLog>) -> io::Result<()> {
        writeln!(self.file, "{line}")?;
        let start = self.lines_written + 1;
        self.lines_written = start + line.bytes().filter(|&byte| byte == b'\n').count();
        if let Some(command) = command {
            command.append(start, self.lines_written);
        }
        Ok(())
    }
}

struct Files {
    log: LogOutput,
    history_path: PathBuf,
    history: History,
}

impl Files {
    fn open(
        location: &SessionLocation,
        history: History,
        pending: Option<LogOutput>,
    ) -> io::Result<Self> {
        let directory = &location.directory;
        fs::create_dir_all(directory)?;
        let timestamp = history
            .datetime
            .with_timezone(&Local)
            .format("%Y-%m-%d_%H-%M-%S%.3f");
        let mut log = tempfile::Builder::new()
            .prefix(&format!("{timestamp}-"))
            .suffix(".log")
            .tempfile_in(directory)?;
        // Keep cleanup from deleting this session while its writer is open.
        flock(log.as_file(), FlockOperation::NonBlockingLockExclusive)?;
        let lines_written = match pending {
            Some(pending) => {
                let mut source = pending.file.into_inner()?;
                source.rewind()?;
                io::copy(&mut source, log.as_file_mut())?;
                pending.lines_written
            }
            None => 0,
        };
        let history_path = log.path().with_extension("json");
        // Publish the current path before the archive can see the metadata file.
        location
            .history_path
            .set(history_path.clone())
            .expect("session files opened once");
        prepare_json(directory, &history)?.persist_noclobber(&history_path)?;
        let (log, _) = match log.keep() {
            Ok(log) => log,
            Err(error) => {
                let _ = fs::remove_file(history_path);
                return Err(error.into());
            }
        };
        Ok(Self {
            log: LogOutput {
                file: BufWriter::new(log),
                lines_written,
            },
            history_path,
            history,
        })
    }

    fn open_on_action(
        location: &SessionLocation,
        datetime: DateTime<Utc>,
        temporary_log: File,
        receiver: &mut mpsc::Receiver<Entry>,
    ) -> io::Result<Option<Self>> {
        let mut pending = LogOutput {
            file: BufWriter::new(temporary_log),
            lines_written: 0,
        };
        while let Some(entry) = receiver.blocking_recv() {
            match entry {
                Entry::Line(line, command) => pending.write_line(&line, command)?,
                Entry::Action(action, started) => {
                    let mut history = History::new(datetime);
                    let id = history.record(action);
                    let files = Self::open(location, history, Some(pending))?;
                    let _ = started.send(id);
                    return Ok(Some(files));
                }
                Entry::Finish => break,
                Entry::FailedActions { .. } => {}
            }
        }
        Ok(None)
    }

    fn write(&mut self, mut receiver: mpsc::Receiver<Entry>) -> io::Result<()> {
        while let Some(entry) = receiver.blocking_recv() {
            match entry {
                Entry::Line(line, command) => self.log.write_line(&line, command)?,
                Entry::Action(action, started) => {
                    let id = self.history.record(action);
                    let _ = started.send(id);
                    self.write_history()?;
                }
                Entry::FailedActions {
                    ids,
                    command,
                    reason,
                } => {
                    let ranges = command.map_or_else(Vec::new, |command| command.ranges());
                    for id in ids {
                        let record = &mut self.history.actions_history[id.0];
                        record.failed = true;
                        record.log_lines.clone_from(&ranges);
                        record.failed_reason = ranges.is_empty().then_some(reason);
                    }
                    self.write_history()?;
                }
                Entry::Finish => break,
            }
            if receiver.is_empty() {
                self.log.file.flush()?;
            }
        }
        self.log.file.flush()
    }

    fn write_history(&mut self) -> io::Result<()> {
        self.log.file.flush()?;
        let directory = self.history_path.parent().expect("session log directory");
        prepare_json(directory, &self.history)?.persist(&self.history_path)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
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

        let history: Value =
            serde_json::from_slice(&fs::read(location.history_path.get().unwrap())?)?;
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
                    !git::remove_branches(&runner, Some(&worktree), repository, &["test".into()])
                        .await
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
        let history: Value =
            serde_json::from_slice(&fs::read(location.history_path.get().unwrap())?)?;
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
                let history: Value =
                    serde_json::from_slice(&fs::read(path.with_extension("json"))?)?;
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
}
