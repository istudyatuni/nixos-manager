use std::process::Stdio;

mod estimate;

use tokio::{process::Command, sync::mpsc};

use crate::{
    command_runner::{CommandRunner, RunError},
    session_log::{Action, FailureReason},
};

#[derive(Clone, Copy, Debug)]
pub struct DiskUsage {
    pub used: u64,
    pub total: u64,
}

impl DiskUsage {
    pub fn read() -> Option<Self> {
        let stats = rustix::fs::statvfs("/nix/store").ok()?;
        Self::from_blocks(stats.f_blocks, stats.f_bavail, stats.f_frsize)
    }

    fn from_blocks(total: u64, available: u64, block_size: u64) -> Option<Self> {
        let used = total.checked_sub(available)?;
        Some(Self {
            used: used.checked_mul(block_size)?,
            total: total.checked_mul(block_size)?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Estimate,
    Clean,
    Optimise,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Estimated(u64),
    Freed(String),
    Empty,
    Completed,
    Interrupted,
    Failed,
}

fn cleanup_summary(line: &str) -> Option<Outcome> {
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

fn optimisation_summary(line: &str) -> Option<Outcome> {
    let (amount, files) = line.split_once(" freed by hard-linking ")?;
    files
        .strip_suffix(" files")
        .or_else(|| files.strip_suffix(" file"))?
        .parse::<u64>()
        .ok()?;
    let amount = amount.trim();
    (!amount.is_empty()).then(|| Outcome::Freed(amount.to_owned()))
}

impl Operation {
    fn summary(self, line: &[u8]) -> Option<Outcome> {
        let line = std::str::from_utf8(line).ok()?.trim();
        match self {
            Self::Estimate => None,
            Self::Clean => cleanup_summary(line),
            Self::Optimise => optimisation_summary(line),
        }
    }

    fn command(self) -> Command {
        let mut command = Command::new("nix-store");
        match self {
            Self::Estimate => command.args(["--gc", "--print-dead"]),
            Self::Clean => command.arg("--gc"),
            Self::Optimise => command.arg("--optimise"),
        };
        command.stdin(Stdio::null());
        command
    }

    pub async fn run<F: Future<Output = ()> + Send>(
        self,
        runner: &CommandRunner,
        interrupt: mpsc::Receiver<()>,
        interrupt_failed: impl FnMut() -> F + Send,
    ) -> Outcome {
        let action = match self {
            Self::Estimate => Action::Estimate,
            Self::Clean => Action::Clean,
            Self::Optimise => Action::Optimise,
        };
        runner
            .track_action(
                action,
                |runner| async move {
                    self.run_command(&runner, self.command(), interrupt, interrupt_failed)
                        .await
                },
                |outcome| {
                    matches!(outcome, Outcome::Failed).then_some(FailureReason::CommandFailed)
                },
            )
            .await
    }

    async fn run_command<F: Future<Output = ()> + Send>(
        self,
        runner: &CommandRunner,
        command: Command,
        mut interrupt: mpsc::Receiver<()>,
        interrupt_failed: impl FnMut() -> F + Send,
    ) -> Outcome {
        if self == Self::Estimate {
            return estimate::run(
                runner,
                command,
                estimate::path_info(),
                &mut interrupt,
                interrupt_failed,
            )
            .await;
        }
        let mut result = Outcome::Completed;
        let status = match runner.start_interruptible(command, &mut interrupt).await {
            Ok(process) => {
                runner
                    .finish_with_output(process, &mut interrupt, interrupt_failed, |line| {
                        if let Some(parsed) = self.summary(line) {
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{ffi::OsStr, time::Duration};

    #[test]
    fn disk_usage_counts_blocks_unavailable_to_users_as_used() {
        for (available, used) in [(15, 85), (0, 100), (100, 0)] {
            let usage = DiskUsage::from_blocks(100, available, 4096).unwrap();
            assert_eq!(usage.used, used * 4096);
            assert_eq!(usage.total, 100 * 4096);
        }
    }

    #[tokio::test]
    async fn collects_only_the_current_commands_summary_and_logs_its_output() {
        for (operation, flag) in [
            (Operation::Clean, "--gc"),
            (Operation::Optimise, "--optimise"),
        ] {
            let cmd = operation.command();
            assert_eq!(cmd.as_std().get_program(), "nix-store");
            assert!(cmd.as_std().get_args().eq([OsStr::new(flag)]));
        }
        let (journal, mut logs) = mpsc::channel(16);
        let runner = CommandRunner::new(journal);
        for (op, line, exit, expected) in [
            (
                Operation::Clean,
                "2 store paths deleted, 7.25 MiB freed",
                "0",
                Outcome::Freed("7.25 MiB".into()),
            ),
            (
                Operation::Clean,
                "0 store paths deleted, 0 bytes freed",
                "0",
                Outcome::Empty,
            ),
            (Operation::Clean, "done", "0", Outcome::Completed),
            (
                Operation::Clean,
                "1 store paths deleted, 1 MiB freed",
                "1",
                Outcome::Failed,
            ),
            (
                Operation::Optimise,
                "512 KiB freed by hard-linking 3 files",
                "0",
                Outcome::Freed("512 KiB".into()),
            ),
            (
                Operation::Optimise,
                "0.00 MiB freed by hard-linking 0 files",
                "0",
                Outcome::Freed("0.00 MiB".into()),
            ),
            (
                Operation::Optimise,
                "2 store paths deleted, 7.25 MiB freed",
                "0",
                Outcome::Completed,
            ),
            (Operation::Optimise, "error", "1", Outcome::Failed),
        ] {
            let mut command = Command::new("sh");
            command.args([
                "-c",
                r#"printf '%s' "$1" >&2; exit "$2""#,
                "fake-nix-store",
                line,
                exit,
            ]);
            let (_sender, interrupt) = mpsc::channel(1);
            assert_eq!(
                op.run_command(&runner, command, interrupt, || async {})
                    .await,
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
        for op in [Operation::Clean, Operation::Optimise] {
            let (cancel, interrupt) = mpsc::channel(1);
            let mut command = Command::new("sh");
            command.args([
                "-c",
                "trap 'echo interrupted >&2; exit 0' INT; echo ready >&2; sleep 4",
            ]);
            let runner = runner.clone();
            let task = tokio::spawn(async move {
                op.run_command(&runner, command, interrupt, || async {})
                    .await
            });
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
}
