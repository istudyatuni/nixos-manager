use std::{
    fs::{self, File},
    io::{self, BufWriter, Write},
    path::{Path, PathBuf},
    thread::{self, JoinHandle},
};

use chrono::Local;
use serde::Serialize;
use tokio::sync::{mpsc, oneshot};

use crate::config::{prepare_json, state_directory};

#[derive(Clone, Copy, Serialize)]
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

enum Entry {
    Line(String),
    Action(Action, oneshot::Sender<ActionId>),
    FailedActions(Vec<ActionId>, Option<CommandLog>),
    Finish,
}

#[derive(Clone, Copy)]
pub struct ActionId(usize);

#[derive(Clone, Default)]
pub struct CommandLog(Arc<Mutex<Vec<LineRange>>>);

#[derive(Clone, Copy, Serialize)]
struct LineRange {
    start: usize,
    end: usize,
}

impl CommandLog {
    fn append(&self, start: usize, end: usize) {
        let mut ranges = self.0.lock().unwrap();
        if let Some(last) = ranges.last_mut()
            && last.end + 1 == start
        {
            last.end = end;
        } else {
            ranges.push(LineRange { start, end });
        }
    }

    fn ranges(&self) -> Vec<LineRange> {
        self.0.lock().unwrap().clone()
    }
}

#[derive(Clone)]
pub struct LogSender(mpsc::Sender<Entry>);

impl LogSender {
    pub async fn line(&self, line: String) {
        let _ = self.0.send(Entry::Line(line)).await;
    }

    pub async fn start_action(&self, action: Action) -> Option<ActionId> {
        let (started, id) = oneshot::channel();
        self.0.send(Entry::Action(action, started)).await.ok()?;
        id.await.ok()
    }

    pub async fn fail_actions(&self, ids: Vec<ActionId>, command: Option<CommandLog>) {
        if !ids.is_empty() {
            let _ = self.0.send(Entry::FailedActions(ids, command)).await;
        }
    }
}

pub struct SessionLog {
    sender: LogSender,
    writer: JoinHandle<()>,
}

impl SessionLog {
    pub fn start() -> io::Result<Self> {
        Self::start_in(&state_directory()?.join("logs"))
    }

    fn start_in(directory: &Path) -> io::Result<Self> {
        let mut files = Files::open(directory)?;
        let (sender, receiver) = mpsc::channel(1024);
        let writer = thread::Builder::new()
            .name("session-log".into())
            .spawn(move || {
                if let Err(error) = files.write(receiver) {
                    eprintln!("nixos-manager: could not write session log: {error}");
                }
            })?;
        Ok(Self {
            sender: LogSender(sender),
            writer,
        })
    }

    pub fn sender(&self) -> LogSender {
        self.sender.clone()
    }

    pub fn finish(self) {
        let _ = self.sender.0.blocking_send(Entry::Finish);
        let _ = self.writer.join();
    }
}

#[derive(Default, Serialize)]
struct History {
    actions_history: Vec<ActionRecord>,
}

#[derive(Serialize)]
struct ActionRecord {
    action: Action,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    failed: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    log_lines: Vec<LineRange>,
}

struct Files {
    log: BufWriter<File>,
    history_path: PathBuf,
    history: History,
}

impl Files {
    fn open(directory: &Path) -> io::Result<Self> {
        fs::create_dir_all(directory)?;
        let timestamp = Local::now().format("%Y-%m-%d_%H-%M-%S%.3f");
        let log = tempfile::Builder::new()
            .prefix(&format!("{timestamp}-"))
            .suffix(".log")
            .tempfile_in(directory)?;
        let history_path = log.path().with_extension("json");
        let history = History::default();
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
            history_path,
            history,
        })
    }

    fn write(&mut self, mut receiver: mpsc::Receiver<Entry>) -> io::Result<()> {
        while let Some(entry) = receiver.blocking_recv() {
            match entry {
                Entry::Line(line) => writeln!(self.log, "{line}")?,
                Entry::Action(action, started) => {
                    let id = ActionId(self.history.actions_history.len());
                    self.history.actions_history.push(ActionRecord {
                        action,
                        failed: false,
                        log_lines: Vec::new(),
                    });
                    let _ = started.send(id);
                    self.write_history()?;
                }
                Entry::FailedActions(ids, command) => {
                    let ranges = command.map_or_else(Vec::new, |command| command.ranges());
                    for id in ids {
                        let record = &mut self.history.actions_history[id.0];
                        record.failed = true;
                        record.log_lines.clone_from(&ranges);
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
    use crate::command_runner::CommandRunner;
    use serde_json::{Value, json};
    use tokio::{process::Command, runtime};

    #[test]
    fn keeps_redacted_logs_and_ordered_actions_across_journal_generations() -> io::Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path();
        let first = SessionLog::start_in(path)?;
        let second = SessionLog::start_in(path)?;
        let (sender, mut journal) = mpsc::channel(16);
        let mut runner = CommandRunner::new(sender)
            .with_session_log(Some(first.sender()))
            .with_secret("test-secret".into());
        runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(async {
                let first_build = runner.start_action(Action::Build).await;
                let first_command = runner.trace_command();
                let mut command = Command::new("printf");
                command.args(["%s\n", "test-secret"]);
                runner.log_command(&command).await;
                runner.log_output_line(b"test-secret").await;
                assert_eq!(journal.recv().await.unwrap().generation, 0);
                assert_eq!(journal.recv().await.unwrap().text, "***");

                runner.next_generation();
                runner.log_output_line(b"interleaved\nother line").await;
                first_command
                    .log_output_line(b"failed output\nmore failed output")
                    .await;
                let boot = runner.start_action(Action::Boot).await;
                let activate = runner.start_action(Action::Activate).await;
                runner.fail_actions([boot, activate], None).await;
                drop(journal);
                let _ = runner
                    .track_action(
                        Action::Rollback,
                        |_| async { Err::<(), _>(()) },
                        Result::is_err,
                    )
                    .await;
                runner.start_action(Action::Build).await;
                runner
                    .fail_actions([first_build], first_command.command_log())
                    .await;
                runner.log_output_line(b"another build").await;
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
                if log.is_empty() {
                    assert_eq!(history, json!({ "actions_history": [] }));
                } else {
                    assert!(log.starts_with("$ printf "));
                    assert!(log.ends_with("\n***\nanother build\n"));
                    assert!(!log.contains("test-secret"));
                    assert_eq!(
                        history,
                        json!({
                            "actions_history": [
                                {
                                    "action": "build", "failed": true,
                                    "log_lines": [{ "start": 1, "end": 2 }, { "start": 5, "end": 6 }]
                                },
                                { "action": "boot", "failed": true },
                                { "action": "activate", "failed": true },
                                { "action": "rollback", "failed": true },
                                { "action": "build" }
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
