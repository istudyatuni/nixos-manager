use std::{collections::HashMap, io, sync::LazyLock, time::Duration};

use regex::Regex;
use serde_json::Value;
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt},
    time::{self, MissedTickBehavior},
};

use super::Event;
use crate::command_runner::CommandRunner;

// ActivityType and ResultType in Nix's logging.hh use separate number spaces.
const FILE_TRANSFER: u64 = 101;
const BUILD_LOG_LINE: u64 = 101;
const PROGRESS: u64 = 105;
const SET_EXPECTED: u64 = 106;
const POST_BUILD_LOG_LINE: u64 = 107;
const INFO_LEVEL: u64 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DownloadProgress {
    pub downloaded: u64,
    pub total: Option<u64>,
}

#[derive(Default)]
struct Downloads {
    // Each progress record replaces the previous byte counts for its transfer.
    transfers: HashMap<u64, (u64, u64)>,
    completed: u64,
    // A worker can announce the size of downloads that have yet to start.
    expected_by_worker: HashMap<u64, u64>,
}

impl Downloads {
    fn snapshot(&self) -> Option<DownloadProgress> {
        let planned: u64 = self.expected_by_worker.values().sum();
        if self.transfers.is_empty() && planned <= self.completed {
            return None;
        }
        let mut downloaded = self.completed;
        let mut expected = self.completed;
        let mut known_sizes = true;
        for &(done, size) in self.transfers.values() {
            downloaded += done;
            expected += size;
            known_sizes &= size > 0;
        }
        let total = if known_sizes {
            expected.max(planned)
        } else {
            planned
        };
        (downloaded > 0 || total > 0).then_some(DownloadProgress {
            downloaded,
            total: (total > 0 && total >= downloaded).then_some(total),
        })
    }

    /// Consume one internal-json record and return its human-readable journal line, if any.
    fn consume(&mut self, line: &[u8]) -> Option<String> {
        let Some(json) = line.strip_prefix(b"@nix ") else {
            return Some(String::from_utf8_lossy(line).into_owned());
        };
        let record: Value = serde_json::from_slice(json).ok()?;
        let visible = record["level"]
            .as_u64()
            .is_some_and(|level| level <= INFO_LEVEL);
        match record["action"].as_str()? {
            "msg" if visible => Some(record["msg"].as_str()?.to_owned()),
            "start" => {
                let text = record["text"].as_str()?;
                if record["type"].as_u64() == Some(FILE_TRANSFER)
                    && text.starts_with("downloading ")
                {
                    self.transfers.insert(record["id"].as_u64()?, (0, 0));
                }
                (visible && !text.is_empty()).then(|| format!("{text}..."))
            }
            "stop" => {
                let id = record["id"].as_u64()?;
                if let Some((done, _)) = self.transfers.remove(&id) {
                    self.completed += done;
                }
                self.expected_by_worker.remove(&id);
                None
            }
            "result" => {
                let id = record["id"].as_u64()?;
                let fields = &record["fields"];
                match record["type"].as_u64()? {
                    PROGRESS => {
                        *self.transfers.get_mut(&id)? = (fields[0].as_u64()?, fields[1].as_u64()?);
                        None
                    }
                    SET_EXPECTED if fields[0].as_u64() == Some(FILE_TRANSFER) => {
                        self.expected_by_worker.insert(id, fields[1].as_u64()?);
                        None
                    }
                    BUILD_LOG_LINE => Some(fields[0].as_str()?.to_owned()),
                    POST_BUILD_LOG_LINE => {
                        Some(format!("post-build-hook: {}", fields[0].as_str()?))
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }
}

// The JSON logger retains terminal formatting even when stderr is a pipe.
static TERMINAL_ESCAPES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\x1b\[[0-?]*[ -/]*[@-~]|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)").unwrap()
});

pub(super) async fn read<F: Future<Output = ()>>(
    mut output: impl AsyncBufRead + Unpin,
    runner: &CommandRunner,
    emit: &impl Fn(Event) -> F,
) -> io::Result<()> {
    let mut downloads = Downloads::default();
    let mut displayed = None;
    let mut refresh = time::interval(Duration::from_millis(150));
    refresh.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut line = Vec::new();
    loop {
        tokio::select! {
            result = output.read_until(b'\n', &mut line) => {
                if result? == 0 {
                    return Ok(());
                }
                let bytes = line.strip_suffix(b"\n").unwrap_or(&line);
                if let Some(message) = downloads.consume(bytes) {
                    let message = TERMINAL_ESCAPES.replace_all(&message, "");
                    for line in message.split('\n') {
                        runner.log_output_line(line.trim_end_matches('\r').as_bytes()).await;
                    }
                }
                line.clear();
            }
            _ = refresh.tick() => {
                let progress = downloads.snapshot();
                if displayed != progress {
                    emit(Event::DownloadProgress(progress)).await;
                    displayed = progress;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::sync::mpsc;

    #[test]
    fn counts_parallel_downloads_and_worker_estimates_without_double_counting() {
        let mut downloads = Downloads::default();
        for line in [
            r#"@nix {"action":"start","id":1,"type":101,"level":4,"text":"downloading 'a'"}"#,
            r#"@nix {"action":"start","id":2,"type":101,"level":4,"text":"downloading 'b'"}"#,
            r#"@nix {"action":"start","id":3,"type":101,"level":4,"text":"uploading 'c'"}"#,
            r#"@nix {"action":"result","id":3,"type":105,"fields":[99,99,0,0]}"#,
            r#"@nix {"action":"result","id":1,"type":105,"fields":[10,100,0,0]}"#,
            r#"@nix {"action":"result","id":1,"type":105,"fields":[20,100,0,0]}"#,
            r#"@nix {"action":"result","id":2,"type":105,"fields":[5,0,0,0]}"#,
        ] {
            assert!(downloads.consume(line.as_bytes()).is_none());
        }
        let expected = |downloaded, total| Some(DownloadProgress { downloaded, total });
        assert_eq!(downloads.snapshot(), expected(25, None));
        downloads.consume(br#"@nix {"action":"result","id":2,"type":105,"fields":[12,50,0,0]}"#);
        assert_eq!(downloads.snapshot(), expected(32, Some(150)));
        for size in [250, 300] {
            let line =
                format!(r#"@nix {{"action":"result","id":4,"type":106,"fields":[101,{size}]}}"#);
            downloads.consume(line.as_bytes());
            assert_eq!(downloads.snapshot(), expected(32, Some(size)));
        }
        downloads.consume(br#"@nix {"action":"result","id":1,"type":105,"fields":[100,100,0,0]}"#);
        downloads.consume(br#"@nix {"action":"stop","id":1}"#);
        assert_eq!(downloads.snapshot(), expected(112, Some(300)));
        downloads.consume(br#"@nix {"action":"stop","id":4}"#);
        assert_eq!(downloads.snapshot(), expected(112, Some(150)));
        downloads.consume(br#"@nix {"action":"stop","id":2}"#);
        assert_eq!(downloads.snapshot(), None);
    }

    #[tokio::test]
    async fn publishes_live_progress_and_clears_it_after_the_last_transfer() {
        use tokio::io::{AsyncWriteExt, BufReader, duplex};

        let (mut writer, reader) = duplex(1024);
        let (journal, _logs) = mpsc::channel(10);
        let runner = CommandRunner::new(journal);
        let (events, mut updates) = mpsc::channel(4);
        let emit = |event| async { events.send(event).await.unwrap() };
        let build = async {
            writer.write_all(br#"@nix {"action":"start","id":1,"type":101,"level":4,"text":"downloading 'archive'"}
@nix {"action":"result","id":1,"type":105,"fields":[31457280,314572800,0,0]}
"#).await.unwrap();
            assert!(matches!(
                updates.recv().await,
                Some(Event::DownloadProgress(Some(DownloadProgress {
                    downloaded: 31_457_280,
                    total: Some(314_572_800)
                })))
            ));
            writer
                .write_all(b"@nix {\"action\":\"stop\",\"id\":1}\n")
                .await
                .unwrap();
            assert!(matches!(
                updates.recv().await,
                Some(Event::DownloadProgress(None))
            ));
            writer.shutdown().await.unwrap();
        };
        time::timeout(Duration::from_secs(5), async {
            let (result, ()) = tokio::join!(read(BufReader::new(reader), &runner, &emit), build);
            result.unwrap();
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn journal_keeps_diagnostics_and_builder_output_as_readable_lines() {
        let (sender, mut journal) = mpsc::channel(10);
        let runner = CommandRunner::new(sender).with_secret("secret".into());
        let output = br#"@nix {"action":"result","id":2,"type":101,"fields":["curl: 30%"]}
@nix {"action":"result","id":2,"type":107,"fields":["hook finished"]}
@nix {"action":"start","id":2,"type":105,"level":3,"text":"building a derivation"}
@nix {"action":"msg","level":4,"msg":"verbose message"}
@nix {"action":"msg","level":0,"msg":"\u001b[31merror:\u001b[0m\nfailed to fetch secret"}
plain stderr"#;
        read(&output[..], &runner, &|_| async {
            panic!("unexpected download")
        })
        .await
        .unwrap();
        drop(runner);
        let mut lines = Vec::new();
        while let Some(line) = journal.recv().await {
            lines.push(line.text);
        }
        assert_eq!(
            lines,
            [
                "curl: 30%",
                "post-build-hook: hook finished",
                "building a derivation...",
                "error:",
                "failed to fetch ***",
                "plain stderr"
            ]
        );
    }
}
