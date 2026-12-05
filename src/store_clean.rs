use std::process::Stdio;

use tokio::{process::Command, sync::mpsc};

use crate::command_runner::{CommandRunner, RunError};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Freed(String),
    Empty,
    Completed,
    Interrupted,
    Failed,
}

fn summary(line: &[u8]) -> Option<Outcome> {
    let line = std::str::from_utf8(line).ok()?.trim();
    let (count, rest) = line.split_once(' ')?;
    let count = count.parse::<u64>().ok()?;
    let amount = rest
        .strip_prefix("store paths deleted, ")
        .or_else(|| rest.strip_prefix("store path deleted, "))?
        .strip_suffix(" freed")?
        .trim();
    if amount.is_empty() {
        return None;
    }
    Some(if count == 0 {
        Outcome::Empty
    } else {
        Outcome::Freed(amount.to_owned())
    })
}

pub fn command() -> Command {
    let mut command = Command::new("nix-store");
    command.arg("--gc").stdin(Stdio::null());
    command
}

pub async fn run<F: Future<Output = ()> + Send>(
    runner: &CommandRunner,
    command: Command,
    mut interrupt: mpsc::Receiver<()>,
    interrupt_failed: impl FnMut() -> F + Send,
) -> Outcome {
    let mut result = Outcome::Completed;
    let status = match runner.start_interruptible(command, &mut interrupt).await {
        Ok(process) => {
            runner
                .finish_with_output(process, &mut interrupt, interrupt_failed, |line| {
                    if let Some(parsed) = summary(line) {
                        result = parsed;
                    }
                })
                .await
        }
        Err(error) => Err(error),
    };
    match status {
        Ok(status) if status.success() => result,
        Err(RunError::Interrupted) => Outcome::Interrupted,
        _ => Outcome::Failed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{ffi::OsStr, time::Duration};

    #[tokio::test]
    async fn collects_only_the_current_commands_summary_and_logs_its_output() {
        let gc = command();
        assert_eq!(gc.as_std().get_program(), "nix-store");
        assert!(gc.as_std().get_args().eq([OsStr::new("--gc")]));
        let (journal, mut logs) = mpsc::channel(16);
        let runner = CommandRunner::new(journal);
        for (line, exit, expected) in [
            (
                "2 store paths deleted, 7.25 MiB freed",
                "0",
                Outcome::Freed("7.25 MiB".into()),
            ),
            ("0 store paths deleted, 0 bytes freed", "0", Outcome::Empty),
            ("done", "0", Outcome::Completed),
            ("1 store paths deleted, 1 MiB freed", "1", Outcome::Failed),
        ] {
            let mut command = Command::new("sh");
            command.args([
                "-c",
                r#"printf '%s' "$1" >&2; exit "$2""#,
                "fake-gc",
                line,
                exit,
            ]);
            let (_sender, interrupt) = mpsc::channel(1);
            assert_eq!(
                run(&runner, command, interrupt, || async {}).await,
                expected
            );
            assert!(logs.recv().await.unwrap().is_command);
            assert_eq!(logs.recv().await.unwrap().text, line);
        }
    }

    #[tokio::test]
    async fn cancellation_reaches_the_process_and_waits_for_its_exit() {
        let (journal, mut logs) = mpsc::channel(16);
        let runner = CommandRunner::new(journal);
        let (cancel, interrupt) = mpsc::channel(1);
        let mut command = Command::new("sh");
        command.args([
            "-c",
            "trap 'echo interrupted; exit 0' INT; echo ready; sleep 4",
        ]);
        let task = tokio::spawn(async move { run(&runner, command, interrupt, || async {}).await });
        tokio::time::timeout(Duration::from_secs(8), async {
            assert!(logs.recv().await.unwrap().is_command);
            assert_eq!(logs.recv().await.unwrap().text, "ready");
            cancel.send(()).await.unwrap();
            assert_eq!(task.await.unwrap(), Outcome::Interrupted);
            assert_eq!(logs.recv().await.unwrap().text, "interrupted");
        })
        .await
        .unwrap();
    }
}
