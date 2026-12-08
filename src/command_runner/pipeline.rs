use std::{
    io,
    process::{ExitStatus, Stdio},
};

use rustix::process::{Pid, Signal, kill_process_group};
use tokio::{
    io::BufReader,
    net::unix::pipe,
    process::{Child, Command},
    sync::mpsc,
};

use super::{COMMAND_PROMPT, CommandRunner, RunError};

struct Pipeline {
    producer: Child,
    consumer: Child,
    group: Pid,
    stderr: BufReader<pipe::Receiver>,
    stdout: io::PipeReader,
}

impl Pipeline {
    async fn spawn(mut producer: Command, mut consumer: Command) -> io::Result<Self> {
        let (consumer_stdin, producer_stdout) = io::pipe()?;
        let (stdout, consumer_stdout) = io::pipe()?;
        let (stderr, diagnostics) = io::pipe()?;
        let stderr = BufReader::new(pipe::Receiver::from_owned_fd(stderr.into())?);

        // Configure the pipes before spawning either child. Dropping each Command
        // after spawn closes the parent's copies of the child's pipe ends.
        producer
            .stdin(Stdio::null())
            .stdout(producer_stdout)
            .stderr(diagnostics.try_clone()?)
            .process_group(0)
            .kill_on_drop(true);
        consumer
            .stdin(consumer_stdin)
            .stdout(consumer_stdout)
            .stderr(diagnostics)
            .kill_on_drop(true);

        let mut first = producer.spawn()?;
        drop(producer);
        let pgid = first.id().expect("newly spawned child") as i32;
        let group = Pid::from_raw(pgid).expect("positive child PID");
        let second = match consumer.process_group(pgid).spawn() {
            Ok(child) => child,
            Err(error) => {
                drop(consumer);
                let _ = kill_process_group(group, Signal::KILL);
                first.wait().await?;
                return Err(error);
            }
        };
        Ok(Self {
            producer: first,
            consumer: second,
            group,
            stderr,
            stdout,
        })
    }
}

impl CommandRunner {
    /// Pipe one command into another. Journal both stderr streams and parse final stdout off-thread.
    pub async fn pipeline_stdout<T: Send + 'static, F: Future<Output = ()> + Send>(
        &self,
        producer: Command,
        consumer: Command,
        interrupt: &mut mpsc::Receiver<()>,
        mut interrupt_failed: impl FnMut() -> F + Send,
        parse: impl FnOnce(io::BufReader<io::PipeReader>) -> io::Result<T> + Send + 'static,
    ) -> Result<(ExitStatus, T), RunError> {
        if interrupt.try_recv().is_ok() {
            return Err(RunError::Interrupted);
        }
        let runner = self.for_command();
        let line = format!(
            "{COMMAND_PROMPT}{} | {}",
            self.command_line(&producer),
            self.command_line(&consumer)
        );
        runner.send_log(line, true).await;
        if interrupt.try_recv().is_ok() {
            return Err(RunError::Interrupted);
        }
        let Pipeline {
            mut producer,
            mut consumer,
            group,
            mut stderr,
            stdout,
        } = match Pipeline::spawn(producer, consumer).await {
            Ok(pipeline) => pipeline,
            Err(error) => {
                runner.log(runner.redact(&error.to_string())).await;
                runner.remember_command_failure();
                return Err(RunError::Launch);
            }
        };

        let read = tokio::task::spawn_blocking(move || parse(io::BufReader::new(stdout)));
        let wait = async {
            let children = async { tokio::join!(producer.wait(), consumer.wait()) };
            tokio::pin!(children);
            let mut interrupted = false;
            loop {
                tokio::select! {
                    biased;
                    statuses = &mut children => break (statuses, interrupted),
                    Some(()) = interrupt.recv(), if !interrupted => {
                        match kill_process_group(group, Signal::INT) {
                            Ok(()) => interrupted = true,
                            Err(error) => {
                                runner.log(runner.redact(&error.to_string())).await;
                                interrupt_failed().await;
                            }
                        }
                    }
                }
            }
        };
        let (((first, second), interrupted), diagnostics, parsed) = tokio::join!(
            wait,
            runner.read_output(&mut stderr, None, None, |_| {}),
            read
        );
        if interrupted {
            return Err(RunError::Interrupted);
        }
        let result = (|| -> io::Result<_> {
            let first = first?;
            let second = second?;
            let status = if second.success() { first } else { second };
            diagnostics?;
            Ok((status, parsed.map_err(io::Error::other)??))
        })();
        match result {
            Ok((status, parsed)) => {
                if !status.success() {
                    runner.remember_command_failure();
                }
                Ok((status, parsed))
            }
            Err(error) => {
                runner.log(runner.redact(&error.to_string())).await;
                runner.remember_command_failure();
                Err(RunError::Wait)
            }
        }
    }
}
