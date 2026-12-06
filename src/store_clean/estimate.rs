use std::{fmt, io};

use serde::{
    Deserialize, Deserializer,
    de::{Error, IgnoredAny, MapAccess, Visitor},
};
use tokio::{process::Command, sync::mpsc};

use super::Outcome;
use crate::command_runner::{CommandRunner, RunError};

pub(super) fn path_info() -> Command {
    let mut command = Command::new("nix");
    command.args([
        "path-info",
        "--size",
        "--json",
        "--json-format",
        "2",
        "--no-pretty",
        "--stdin",
        "--extra-experimental-features",
        "nix-command",
    ]);
    command
}

pub(super) async fn run<F: Future<Output = ()> + Send>(
    runner: &CommandRunner,
    list: Command,
    query: Command,
    interrupt: &mut mpsc::Receiver<()>,
    interrupt_failed: impl FnMut() -> F + Send,
) -> Outcome {
    match runner
        .pipeline_stdout(list, query, interrupt, interrupt_failed, sum_sizes)
        .await
    {
        Ok((status, total)) if status.success() => Outcome::Estimated(total),
        Err(RunError::Interrupted) => Outcome::Interrupted,
        _ => Outcome::Failed,
    }
}

fn sum_sizes(reader: impl io::Read) -> io::Result<u64> {
    #[derive(Deserialize)]
    struct Report {
        version: u32,
        #[serde(rename = "info", deserialize_with = "sum_info")]
        total: u64,
    }

    let report: Report = serde_json::from_reader(reader)?;
    if report.version != 2 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "unsupported nix path-info JSON version",
        ));
    }
    Ok(report.total)
}

fn sum_info<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u64, D::Error> {
    #[derive(Deserialize)]
    struct PathInfo {
        #[serde(rename = "narSize")]
        nar_size: u64,
    }

    struct Sizes;
    impl<'de> Visitor<'de> for Sizes {
        type Value = u64;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("a map of store paths to path information")
        }

        fn visit_map<A: MapAccess<'de>>(self, mut info: A) -> Result<u64, A::Error> {
            let mut total = 0u64;
            while let Some((_, entry)) = info.next_entry::<IgnoredAny, Option<PathInfo>>()? {
                let Some(entry) = entry else { continue };
                total = total
                    .checked_add(entry.nar_size)
                    .ok_or_else(|| A::Error::custom("total NAR size overflow"))?;
            }
            Ok(total)
        }
    }
    deserializer.deserialize_map(Sizes)
}

#[cfg(test)]
mod tests {
    use std::{env, os::unix::fs::symlink, path::Path, time::Duration};

    use super::*;
    use crate::store_clean::Operation;

    #[test]
    fn sums_nar_sizes_and_rejects_invalid_or_incomplete_reports() {
        let report = r#"{"info":{"go":{"references":["another-path"],"narSize":239090592},"other":{"narSize":4440}},"storeDir":"/nix/store","version":2}"#;
        assert_eq!(sum_sizes(report.as_bytes()).unwrap(), 239095032);
        assert_eq!(
            sum_sizes(br#"{"info":{"gone":null},"version":2}"#.as_slice()).unwrap(),
            0
        );
        for report in [
            r#"{"info":{"a":{}},"version":2}"#,
            r#"{"info":{"a":{"narSize":-1}},"version":2}"#,
            r#"{"info":{"a":{"narSize":18446744073709551615},"b":{"narSize":1}},"version":2}"#,
            r#"{"info":{},"version":1}"#,
            r#"{"info":{},"version":2"#,
        ] {
            assert!(sum_sizes(report.as_bytes()).is_err());
        }
    }

    fn fixture(directory: &Path) -> (Command, Command) {
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/store-estimate.sh");
        for program in ["nix-store", "nix"] {
            symlink(&script, directory.join(program)).unwrap();
        }
        let path = env::var_os("PATH").unwrap();
        let path =
            env::join_paths(std::iter::once(directory.to_owned()).chain(env::split_paths(&path)))
                .unwrap();
        let mut list = Operation::Estimate.command();
        let mut query = path_info();
        list.env("PATH", &path);
        query.env("PATH", path);
        (list, query)
    }

    #[tokio::test]
    async fn pipes_dead_paths_once_and_logs_only_commands_and_diagnostics() {
        for (count, mode, expected) in [
            (0, "success", Outcome::Estimated(0)),
            (2, "success", Outcome::Estimated(7824)),
            (2, "missing-path", Outcome::Estimated(4440)),
            (4096, "success", Outcome::Estimated(3384 + 4095 * 4440)),
            (2, "list-failure", Outcome::Failed),
            (2, "query-failure", Outcome::Failed),
        ] {
            let directory = tempfile::tempdir().unwrap();
            let (mut list, mut query) = fixture(directory.path());
            for command in [&mut list, &mut query] {
                // Both fixtures use only shell builtins here. No shell is on their PATH.
                command
                    .env("PATH", directory.path())
                    .env("TEST_MODE", mode)
                    .env("TEST_PATH_COUNT", count.to_string());
            }
            let (journal, mut logs) = mpsc::channel(16);
            let runner = CommandRunner::new(journal);
            let (_cancel, mut interrupt) = mpsc::channel(1);
            let result = tokio::time::timeout(
                Duration::from_secs(10),
                run(&runner, list, query, &mut interrupt, || async {}),
            )
            .await
            .unwrap();
            assert_eq!(result, expected);
            let line = logs.try_recv().unwrap();
            assert!(
                line.is_command
                    && line
                        .text
                        .starts_with("$ nix-store --gc --print-dead | nix path-info ")
            );
            let mut diagnostics = Vec::new();
            while let Ok(line) = logs.try_recv() {
                diagnostics.push(line.text);
            }
            let mut expected = vec!["looking for roots", "reading path information"];
            if mode == "missing-path" {
                expected.extend([
                    "don't know how to build these paths:",
                    "  /nix/store/path-0",
                ]);
            }
            diagnostics.sort();
            expected.sort();
            assert_eq!(diagnostics, expected);
        }
    }

    #[tokio::test]
    async fn missing_consumer_does_not_leave_the_producer_running() {
        let mut list = Command::new("sleep");
        list.arg("60");
        let directory = tempfile::tempdir().unwrap();
        let query = Command::new(directory.path().join("missing-nix"));
        let (journal, _logs) = mpsc::channel(16);
        let runner = CommandRunner::new(journal);
        let (_cancel, mut interrupt) = mpsc::channel(1);

        let outcome = tokio::time::timeout(
            Duration::from_secs(3),
            run(&runner, list, query, &mut interrupt, || async {}),
        )
        .await
        .expect("producer must be stopped on a launch error");
        assert_eq!(outcome, Outcome::Failed);
    }

    #[tokio::test]
    async fn interrupts_both_pipeline_processes() {
        let directory = tempfile::tempdir().unwrap();
        let (mut list, mut query) = fixture(directory.path());
        list.env("TEST_MODE", "interrupt");
        query.env("TEST_MODE", "interrupt");
        let (journal, mut logs) = mpsc::channel(16);
        let runner = CommandRunner::new(journal);
        let (cancel, mut interrupt) = mpsc::channel(1);
        let task =
            tokio::spawn(
                async move { run(&runner, list, query, &mut interrupt, || async {}).await },
            );
        tokio::time::timeout(Duration::from_secs(8), async {
            let mut ready = 0;
            while ready < 2 {
                let line = logs.recv().await.unwrap();
                if line.text.ends_with("-ready") {
                    ready += 1;
                }
            }
            cancel.send(()).await.unwrap();
            assert_eq!(task.await.unwrap(), Outcome::Interrupted);
            let mut signals = vec![];
            while let Some(line) = logs.recv().await {
                signals.push(line.text);
            }
            signals.sort();
            assert_eq!(signals, ["consumer-interrupted", "producer-interrupted"]);
        })
        .await
        .unwrap();
    }
}
