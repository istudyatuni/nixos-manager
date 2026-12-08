use std::{
    fs::{self, File},
    io::{self, BufWriter, Write},
    path::{Path, PathBuf},
    thread::{self, JoinHandle},
};

use chrono::Local;
use serde::Serialize;
use tokio::sync::mpsc;

use crate::config::{prepare_json, state_directory};

#[derive(Clone, Copy, Serialize)]
#[serde(tag = "action", rename_all = "snake_case")]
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
    Actions(&'static [Action]),
    Finish,
}

#[derive(Clone)]
pub struct LogSender(mpsc::Sender<Entry>);

impl LogSender {
    pub async fn line(&self, line: String) {
        let _ = self.0.send(Entry::Line(line)).await;
    }

    pub async fn actions(&self, actions: &'static [Action]) {
        let _ = self.0.send(Entry::Actions(actions)).await;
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
    actions_history: Vec<Action>,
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
                Entry::Actions(actions) => {
                    self.log.flush()?;
                    self.history.actions_history.extend_from_slice(actions);
                    let directory = self.history_path.parent().expect("session log directory");
                    prepare_json(directory, &self.history)?.persist(&self.history_path)?;
                }
                Entry::Finish => break,
            }
            if receiver.is_empty() {
                self.log.flush()?;
            }
        }
        self.log.flush()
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
                runner.record_actions(&[Action::Build]).await;
                let mut command = Command::new("printf");
                command.args(["%s\n", "test-secret"]);
                runner.log_command(&command).await;
                runner.log_output_line(b"test-secret").await;
                assert_eq!(journal.recv().await.unwrap().generation, 0);
                assert_eq!(journal.recv().await.unwrap().text, "***");

                runner.next_generation();
                runner
                    .record_actions(&[Action::Boot, Action::Activate])
                    .await;
                drop(journal);
                runner.record_actions(&[Action::Rollback]).await;
                runner.record_actions(&[Action::Build]).await;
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
                                { "action": "build" },
                                { "action": "boot" },
                                { "action": "activate" },
                                { "action": "rollback" },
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
