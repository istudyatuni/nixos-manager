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
#[cfg(test)]
mod tests;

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
