use std::{
    env,
    ffi::{OsStr, OsString},
    io,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use nixos_manager_apply_protocol::{Mode, NIX_ENV, system_script};
use rustix::fs::{Access, access};
use tokio::{fs, process::Command, sync::mpsc};
use url::Url;

use crate::{
    command_runner::{CommandRunner, RunError, RunningCommand},
    config::{Config, state_directory},
    git::{self, WorkingCopy},
    session_log::{Action, FailureReason},
};

const PKEXEC: &str = "/run/wrappers/bin/pkexec";
const NIX: &str = "nix";
const NIX_STORE: &str = "/run/current-system/sw/bin/nix-store";

mod apply;
pub(crate) use apply::helper_command;
pub mod history;
mod progress;
mod sleep;
mod state;

pub use history::Build;
pub use progress::DownloadProgress;

#[derive(Clone, Copy, Default)]
pub struct Steps {
    pub boot: bool,
    pub activate: bool,
}

impl Steps {
    pub const ACTIVATE: Self = Self {
        boot: false,
        activate: true,
    };

    pub fn applies(self) -> bool {
        self.boot || self.activate
    }

    fn apply_mode(self) -> Option<Mode> {
        match (self.boot, self.activate) {
            (false, false) => None,
            (true, false) => Some(Mode::Boot),
            (false, true) => Some(Mode::Activate),
            (true, true) => Some(Mode::BootAndActivate),
        }
    }
}

#[derive(Clone, Copy, Default)]
pub struct Tools {
    nix: bool,
    pkexec: bool,
    apply_helper: bool,
    nix_env: bool,
}

impl Tools {
    pub fn detect() -> Self {
        Self {
            nix: env::var_os("PATH").is_some_and(|path| {
                env::split_paths(&path).any(|directory| executable(&directory.join(NIX)))
            }),
            pkexec: executable(Path::new(PKEXEC)),
            apply_helper: apply::helper_path().is_some(),
            nix_env: executable(Path::new(NIX_ENV)),
        }
    }

    pub fn missing(self, needs_build: bool, steps: Steps) -> impl Iterator<Item = &'static str> {
        [
            (needs_build && !self.nix, NIX),
            (steps.applies() && !self.pkexec, PKEXEC),
            (steps.applies() && !self.apply_helper, apply::HELPER_NAME),
            (steps.boot && !self.nix_env, NIX_ENV),
        ]
        .into_iter()
        .filter_map(|(missing, program)| missing.then_some(program))
    }

    pub fn missing_for_generation_removal(self) -> Option<&'static str> {
        self.missing(
            false,
            Steps {
                boot: true,
                activate: false,
            },
        )
        .next()
    }
}

fn executable(path: &Path) -> bool {
    path.is_file() && access(path, Access::EXEC_OK).is_ok()
}

impl Build {
    pub fn matches_worktree(&self, status: &WorkingCopy) -> bool {
        status.clean_head().is_some_and(|head| {
            matches!(&self.source, history::Source::Built { revision, .. } if revision.as_deref() == Some(head))
        })
    }
}

#[derive(Clone, Copy)]
pub enum Step {
    History,
    Inspect,
    Authorize,
    Build,
    Register,
    Boot,
    Activate,
    BootAndActivate,
}

#[derive(Clone, Copy)]
pub enum Error {
    Cancelled,
    AuthorizationFailed,
    Exited(i32),
    Interrupted,
    LaunchFailed,
    WaitFailed,
    InvalidRepository,
    Unsynced,
    MissingHostname,
    InvalidPath,
    MissingFlake,
    BuildResult,
    BuildOutdated,
    RebuildBusy,
    RebuildLock,
    History,
    TargetUnavailable,
}

#[derive(Clone)]
pub enum Event {
    Inspected(WorkingCopy),
    Started(Step),
    SleepInhibited(bool),
    Built(Arc<Build>),
    DownloadProgress(Option<DownloadProgress>),
    InterruptFailed,
    Finished(Result<(), Error>),
}

pub struct Run {
    pub steps: Steps,
    pub ready: bool,
    pub step: Step,
    pub outcome: Option<Result<(), Error>>,
    pub interrupting: bool,
    pub sleep_inhibited: bool,
    pub download: Option<DownloadProgress>,
}

impl Run {
    pub fn new(steps: Steps, ready: bool) -> Self {
        Self {
            steps,
            ready,
            step: Step::History,
            outcome: None,
            interrupting: false,
            sleep_inhibited: false,
            download: None,
        }
    }

    pub fn is_running(&self) -> bool {
        self.outcome.is_none()
    }

    pub fn succeeded(&self) -> bool {
        matches!(self.outcome, Some(Ok(())))
    }

    pub fn failed(&self) -> bool {
        matches!(self.outcome, Some(Err(error)) if !matches!(error, Error::Cancelled))
    }
}

#[derive(Clone)]
pub enum ReadyTarget {
    Selected(PathBuf),
    Quick(history::QuickRollback),
}

impl ReadyTarget {
    pub fn path(&self) -> &Path {
        match self {
            Self::Selected(path) => path,
            Self::Quick(rollback) => &rollback.target,
        }
    }
}

pub enum Request {
    Repository {
        config: Box<Config>,
        steps: Steps,
        cached: Option<Arc<Build>>,
    },
    Ready(ReadyTarget),
}

pub async fn run<F: Future<Output = ()> + Send>(
    runner: &CommandRunner,
    request: Request,
    mut interrupt: mpsc::Receiver<()>,
    emit: impl Fn(Event) -> F + Sync + Send,
) -> Result<(), Error> {
    let directory = state_directory().map_err(|_| Error::RebuildLock)?;
    let _rebuild_lock = tokio::task::spawn_blocking(move || state::Lock::for_rebuild(&directory))
        .await
        .map_err(|_| Error::RebuildLock)??;
    let mut session = loop {
        if interrupt.try_recv().is_ok() {
            return Err(Error::Interrupted);
        }
        match tokio::task::spawn_blocking(history::Session::open).await {
            Ok(Ok(session)) => break session,
            Ok(Err(error)) if error.kind() == io::ErrorKind::WouldBlock => {
                tokio::select! {
                    Some(()) = interrupt.recv() => return Err(Error::Interrupted),
                    () = tokio::time::sleep(Duration::from_millis(150)) => {}
                }
            }
            Ok(Err(error)) => return Err(history_error(error)),
            Err(_) => return Err(Error::History),
        }
    };

    match request {
        Request::Repository {
            config,
            steps,
            cached,
        } => {
            rebuild(
                runner,
                &config,
                steps,
                cached,
                &mut session,
                &mut interrupt,
                &emit,
            )
            .await
        }
        Request::Ready(target) => {
            let snapshot = session.snapshot();
            let path = target.path();
            if matches!(&target, ReadyTarget::Quick(expected) if snapshot.quick_rollback.as_ref() != Some(expected))
                || !snapshot
                    .targets
                    .iter()
                    .any(|entry| entry.store_path == path && !entry.system.active)
            {
                return Err(Error::TargetUnavailable);
            }
            let operation = match &target {
                ReadyTarget::Selected(_) => apply::Operation::Apply(Mode::Activate),
                ReadyTarget::Quick(_) => apply::Operation::Rollback,
            };
            apply_ready(
                runner,
                &mut session,
                &mut None,
                operation,
                path,
                &mut interrupt,
                &emit,
            )
            .await
        }
    }
}

async fn rebuild<F: Future<Output = ()> + Send>(
    runner: &CommandRunner,
    config: &Config,
    steps: Steps,
    cached: Option<Arc<Build>>,
    session: &mut history::Session,
    interrupt: &mut mpsc::Receiver<()>,
    emit: &(impl Fn(Event) -> F + Sync),
) -> Result<(), Error> {
    emit(Event::Started(Step::Inspect)).await;
    let inspection = tokio::select! {
        biased;
        Some(()) = interrupt.recv() => return Err(Error::Interrupted),
        result = git::inspect(runner, config) => result,
    };
    let status = match inspection {
        Ok(status) => status,
        Err(_) => {
            emit(Event::Inspected(WorkingCopy::default())).await;
            return Err(Error::InvalidRepository);
        }
    };
    emit(Event::Inspected(status.clone())).await;
    if !status.matches_revision {
        return Err(Error::Unsynced);
    }

    let mode = steps.apply_mode();
    if let Some(build) = cached {
        if !build.matches_worktree(&status) {
            return Err(Error::BuildOutdated);
        }
        if !session.cached(&build) {
            return Err(Error::BuildResult);
        }
        return match mode {
            Some(mode) => {
                apply_ready(
                    runner,
                    session,
                    &mut None,
                    apply::Operation::Apply(mode),
                    &build.store_path,
                    interrupt,
                    emit,
                )
                .await
            }
            None => Ok(()),
        };
    }

    let revision = status.clean_head();
    let selector = system_selector(config, revision).await?;
    let head = status.commit.as_deref();
    let source = history::Source::Built {
        revision: revision.map(str::to_owned),
        branch: status.branch,
    };
    // Authorize before a combined run so a cancelled prompt does not start a build.
    let mut helper = match mode {
        Some(mode) => Some(apply::authorize(runner, mode, interrupt, emit).await?),
        None => None,
    };
    let build_result = runner
        .track_action(
            Action::Build,
            |runner| {
                let session = &mut *session;
                let interrupt = &mut *interrupt;
                async move { build(&runner, session, selector, source, head, interrupt, emit).await }
            },
            action_failure_reason,
        )
        .await;
    let result = match build_result {
        Ok(build) => match mode {
            Some(mode) => {
                apply_ready(
                    runner,
                    session,
                    &mut helper,
                    apply::Operation::Apply(mode),
                    &build.store_path,
                    interrupt,
                    emit,
                )
                .await
            }
            None => Ok(()),
        },
        Err(error) => {
            if let Err(cleanup) = session.discard_empty_build() {
                eprintln!("nixos-manager: could not remove empty build directory: {cleanup}");
            }
            Err(error)
        }
    };
    if let Some(helper) = helper {
        // EOF makes the helper exit if the target could not be handed off.
        let _ = runner
            .finish(helper, interrupt, || emit(Event::InterruptFailed))
            .await;
    }
    result
}

async fn build<F: Future<Output = ()> + Send>(
    runner: &CommandRunner,
    session: &mut history::Session,
    selector: OsString,
    source: history::Source,
    head: Option<&str>,
    interrupt: &mut mpsc::Receiver<()>,
    emit: &(impl Fn(Event) -> F + Sync),
) -> Result<Arc<Build>, Error> {
    emit(Event::Started(Step::Build)).await;
    let root = session.start_build(source, head).map_err(history_error)?;
    let mut command = Command::new(NIX);
    command
        .args([
            "--extra-experimental-features",
            "nix-command flakes",
            "build",
            "-L",
            "--log-format",
            "internal-json",
            "--no-write-lock-file",
            "--out-link",
        ])
        .arg(&root)
        .arg(selector)
        .stdin(std::process::Stdio::null());
    let sleep_runner = runner.without_failure_tracking();
    let inhibitor = tokio::select! {
        biased;
        Some(()) = interrupt.recv() => return Err(Error::Interrupted),
        inhibitor = sleep::inhibit(&sleep_runner) => inhibitor,
    };
    if inhibitor.is_some() {
        emit(Event::SleepInhibited(true)).await;
    }
    let status = async {
        let process = runner.start_interruptible(command, interrupt).await?;
        runner
            .finish_reading(
                process,
                interrupt,
                || emit(Event::InterruptFailed),
                |output, runner| async move { progress::read(output, &runner, emit).await },
            )
            .await
    }
    .await;
    if inhibitor.is_some() {
        drop(inhibitor);
        emit(Event::SleepInhibited(false)).await;
    }
    check_status(status?)?;

    let path = history::resolve_system(&root).ok_or(Error::BuildResult)?;
    let build = Arc::new(session.finish_build(&path).map_err(history_error)?);
    if matches!(
        &build.source,
        history::Source::Built {
            revision: Some(_),
            ..
        }
    ) {
        emit(Event::Built(Arc::clone(&build))).await;
    }
    Ok(build)
}

async fn apply_ready<F: Future<Output = ()> + Send>(
    runner: &CommandRunner,
    session: &mut history::Session,
    helper: &mut Option<RunningCommand>,
    operation: apply::Operation,
    path: &Path,
    interrupt: &mut mpsc::Receiver<()>,
    emit: &(impl Fn(Event) -> F + Sync),
) -> Result<(), Error> {
    system_script(path).map_err(|_| Error::BuildResult)?;
    let mode = operation.mode();
    let current = history::current_system();
    let to_pin = current
        .as_deref()
        .filter(|path| session.needs_pin(mode, path));
    session
        .start_operation(mode, path, current.clone())
        .map_err(history_error)?;
    let result = async {
        if let Some(previous) = to_pin {
            emit(Event::Started(Step::History)).await;
            let root = session
                .start_build(
                    history::Source::Imported {
                        discovered_at: std::time::SystemTime::now().into(),
                    },
                    None,
                )
                .map_err(history_error)?;
            let mut command = Command::new(NIX_STORE);
            command
                .args(["--realise", "--add-root"])
                .arg(&root)
                .arg(previous);
            let status = runner
                .interruptible(command, interrupt, || emit(Event::InterruptFailed))
                .await?;
            check_status(status)?;
            session.finish_build(previous).map_err(history_error)?;
        }
        let helper = match helper.take() {
            Some(helper) => helper,
            None => apply::authorize(runner, mode, interrupt, emit).await?,
        };
        apply::apply(runner, helper, operation, path, interrupt, emit, || {
            session.registered().map_err(history_error)
        })
        .await
    }
    .await;
    let outcome = match result {
        Ok(()) => history::Outcome::Succeeded,
        Err(Error::Cancelled) => history::Outcome::Cancelled,
        Err(Error::Interrupted) => history::Outcome::Interrupted,
        Err(_) => history::Outcome::Failed,
    };
    session
        .finish_operation(outcome, history::current_system())
        .map_err(history_error)?;
    result
}

fn history_error(error: io::Error) -> Error {
    eprintln!("nixos-manager: {error}");
    Error::History
}

fn check_status(status: std::process::ExitStatus) -> Result<(), Error> {
    match status.code() {
        Some(0) => Ok(()),
        Some(code) => Err(Error::Exited(code)),
        None => Err(Error::Interrupted),
    }
}

fn action_failure_reason<T>(result: &Result<T, Error>) -> Option<FailureReason> {
    Some(match result.as_ref().err()? {
        Error::Cancelled | Error::Interrupted => return None,
        Error::Exited(_) => FailureReason::CommandFailed,
        Error::LaunchFailed => FailureReason::CommandLaunchFailed,
        Error::WaitFailed => FailureReason::CommandWaitFailed,
        Error::BuildResult => FailureReason::BuildResultInvalid,
        Error::History => FailureReason::BuildHistoryWriteFailed,
        _ => FailureReason::RebuildFailed,
    })
}

impl From<RunError> for Error {
    fn from(error: RunError) -> Self {
        match error {
            RunError::Interrupted => Self::Interrupted,
            RunError::Launch => Self::LaunchFailed,
            RunError::Wait => Self::WaitFailed,
        }
    }
}

async fn system_selector(config: &Config, head: Option<&str>) -> Result<OsString, Error> {
    let mut selector = flake_reference(&config.path, &config.flake_directory, head).await?;
    let system = rustix::system::uname();
    let hostname = system.nodename().to_bytes();
    if hostname.is_empty() {
        return Err(Error::MissingHostname);
    }
    selector.push("#nixosConfigurations.\"");
    selector.push(OsStr::from_bytes(hostname));
    selector.push("\".config.system.build.toplevel");
    Ok(selector)
}

async fn flake_reference(
    repository: &Path,
    directory: &Path,
    head: Option<&str>,
) -> Result<OsString, Error> {
    let root = fs::canonicalize(repository)
        .await
        .map_err(|_| Error::InvalidPath)?;
    let path = fs::canonicalize(root.join(directory))
        .await
        .map_err(|_| Error::MissingFlake)?;
    let relative = path.strip_prefix(&root).map_err(|_| Error::InvalidPath)?;
    let file = fs::canonicalize(path.join("flake.nix"))
        .await
        .map_err(|_| Error::MissingFlake)?;
    if !file.starts_with(&root) {
        return Err(Error::InvalidPath);
    }
    if !fs::metadata(file)
        .await
        .is_ok_and(|metadata| metadata.is_file())
    {
        return Err(Error::MissingFlake);
    }

    let path_bytes = path.as_os_str().as_bytes();
    if head.is_none() && !path_bytes.contains(&b'#') && !path_bytes.contains(&b'?') {
        return Ok(path.into_os_string());
    }

    // Pin a clean build to the inspected commit even if the worktree changes during evaluation.
    let mut url = Url::from_file_path(&root).map_err(|_| Error::InvalidPath)?;
    let mut parameters = Vec::new();
    if !relative.as_os_str().is_empty() {
        let encoded: String =
            url::form_urlencoded::byte_serialize(relative.as_os_str().as_bytes()).collect();
        parameters.push(format!("dir={}", encoded.replace('+', "%20")));
    }
    if let Some(head) = head {
        parameters.push(format!("rev={head}"));
    }
    url.set_query(Some(&parameters.join("&")));
    Ok(format!("git+{url}").into())
}
