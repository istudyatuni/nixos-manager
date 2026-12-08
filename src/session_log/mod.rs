use std::{
    fs::{self, File},
    io::{self, BufWriter, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
};

use chrono::{DateTime, Local, Utc};
use rustix::fs::{FlockOperation, Mode, OFlags, flock, open};
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, oneshot};

use crate::config::{LogRetention, prepare_json, state_directory};

pub mod archive;
pub mod retention;

fn directory() -> io::Result<PathBuf> {
    Ok(state_directory()?.join("logs"))
}

fn remove_session(history_path: &Path) -> io::Result<()> {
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
    let _locked_log = match log {
        Ok(log) => {
            flock(&log, FlockOperation::NonBlockingLockExclusive)?;
            remove_if_present(&log_path)?;
            Some(log)
        }
        // A previous attempt may have removed the log before removing its metadata.
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    remove_if_present(history_path)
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
    Build,
    Activate,
    Rollback,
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
    RepositoryHasLocalChanges,
    RepositoryRevisionMismatch,
    BuildResultInvalid,
    BuildHistoryWriteFailed,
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
    history_path: Arc<Path>,
}

impl LogSender {
    pub fn history_path(&self) -> &Path {
        &self.history_path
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

pub struct SessionLog {
    sender: LogSender,
    writer: JoinHandle<()>,
}

impl SessionLog {
    pub fn start(retention: LogRetention) -> io::Result<Option<Self>> {
        if retention == LogRetention::Disabled {
            return Ok(None);
        }
        Self::start_in(&directory()?).map(Some)
    }

    fn start_in(directory: &Path) -> io::Result<Self> {
        let mut files = Files::open(directory, Utc::now())?;
        let (entries, receiver) = mpsc::channel(1024);
        let sender = LogSender {
            entries,
            history_path: Arc::from(files.history_path.as_path()),
        };
        let writer = thread::Builder::new()
            .name("session-log".into())
            .spawn(move || {
                if let Err(error) = files.write(receiver) {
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

struct Files {
    log: BufWriter<File>,
    lines_written: usize,
    history_path: PathBuf,
    history: History,
}

impl Files {
    fn open(directory: &Path, datetime: DateTime<Utc>) -> io::Result<Self> {
        fs::create_dir_all(directory)?;
        let timestamp = datetime
            .with_timezone(&Local)
            .format("%Y-%m-%d_%H-%M-%S%.3f");
        let log = tempfile::Builder::new()
            .prefix(&format!("{timestamp}-"))
            .suffix(".log")
            .tempfile_in(directory)?;
        // Keep cleanup from deleting this session while its writer is open.
        flock(log.as_file(), FlockOperation::NonBlockingLockExclusive)?;
        let history_path = log.path().with_extension("json");
        let history = History {
            datetime,
            actions_history: Vec::new(),
        };
        prepare_json(directory, &history)?.persist_noclobber(&history_path)?;
        let (log, _) = match log.keep() {
            Ok(log) => log,
            Err(error) => {
                let _ = fs::remove_file(history_path);
                return Err(error.into());
            }
        };
        Ok(Self {
            log: BufWriter::new(log),
            lines_written: 0,
            history_path,
            history,
        })
    }

    fn write(&mut self, mut receiver: mpsc::Receiver<Entry>) -> io::Result<()> {
        while let Some(entry) = receiver.blocking_recv() {
            match entry {
                Entry::Line(line, command) => {
                    writeln!(self.log, "{line}")?;
                    let start = self.lines_written + 1;
                    self.lines_written = start + line.bytes().filter(|&byte| byte == b'\n').count();
                    if let Some(command) = command {
                        command.append(start, self.lines_written);
                    }
                }
                Entry::Action(action, started) => {
                    let id = ActionId(self.history.actions_history.len());
                    self.history.actions_history.push(ActionRecord {
                        action,
                        failed: false,
                        log_lines: Vec::new(),
                        failed_reason: None,
                    });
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
                self.log.flush()?;
            }
        }
        self.log.flush()
    }

    fn write_history(&mut self) -> io::Result<()> {
        self.log.flush()?;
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
    fn keeps_redacted_logs_and_ordered_actions_when_the_journal_closes() -> io::Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path();
        let first = SessionLog::start_in(path)?;
        let second = SessionLog::start_in(path)?;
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
