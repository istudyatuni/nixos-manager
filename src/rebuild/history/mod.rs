use std::{
    cmp::Reverse,
    collections::{BTreeMap, HashSet},
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    time::SystemTime,
};

use chrono::{DateTime, Utc};
use nixos_manager_apply_protocol::{
    Mode,
    system::{State as SystemState, Target as SystemTarget},
    system_script,
};
use serde::{Deserialize, Serialize};

use super::state;
use crate::config::{prepare_json, read_json, state_directory};

const VERSION: u32 = 1;
const HISTORY_FILE: &str = "history.json";
const AUTO_ROOTS: &str = "/nix/var/nix/gcroots/auto";
mod generations;
mod removal;
pub(super) use nixos_manager_apply_protocol::system::{current_system, resolve_system};
pub use removal::{Removal, remove};

#[derive(Serialize, Deserialize)]
struct History {
    version: u32,
    builds: Vec<Build>,
    pending_build: Option<PendingBuild>,
    operations: Vec<Operation>,
}

impl Default for History {
    fn default() -> Self {
        Self {
            version: VERSION,
            builds: Vec::new(),
            pending_build: None,
            operations: Vec::new(),
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Build {
    id: String,
    pub store_path: PathBuf,
    gc_root: PathBuf,
    pub source: Source,
    pub built_at: Option<DateTime<Utc>>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Source {
    Built {
        branch: Option<String>,
        revision: Option<String>,
    },
    Imported {
        discovered_at: DateTime<Utc>,
    },
}

#[derive(Serialize, Deserialize)]
struct PendingBuild {
    id: String,
    source: Source,
    started_at: DateTime<Utc>,
}

impl PendingBuild {
    fn gc_root(&self) -> io::Result<PathBuf> {
        result_link(&self.id)
    }

    fn complete(self, gc_root: PathBuf, store_path: PathBuf, time: DateTime<Utc>) -> Build {
        let built_at = matches!(self.source, Source::Built { .. }).then_some(time);
        Build {
            id: self.id,
            store_path,
            gc_root,
            built_at,
            source: self.source,
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Operation {
    mode: ApplyMode,
    target: PathBuf,
    started_at: DateTime<Utc>,
    previous_active: Option<PathBuf>,
    active_after: Option<PathBuf>,
    registered: bool,
    outcome: Outcome,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum ApplyMode {
    #[serde(rename = "boot")]
    Boot,
    #[serde(rename = "test")]
    Test,
    #[serde(rename = "switch")]
    Switch,
}

impl From<Mode> for ApplyMode {
    fn from(mode: Mode) -> Self {
        match mode {
            Mode::Boot => Self::Boot,
            Mode::Activate => Self::Test,
            Mode::BootAndActivate => Self::Switch,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Outcome {
    Pending,
    Succeeded,
    Cancelled,
    Interrupted,
    Failed,
}

#[derive(Clone, Default)]
pub struct Snapshot {
    pub targets: Vec<Target>,
    pub generation_dates: BTreeMap<u64, DateTime<Utc>>,
    pub quick_rollback: Option<QuickRollback>,
    pub unavailable: bool,
    switch_boot_target: Option<PathBuf>,
}

impl Snapshot {
    pub async fn with_kernel_versions(
        mut self,
        runner: crate::command_runner::CommandRunner,
    ) -> Self {
        let generations = generations::GenerationList::read(&runner).await;
        tokio::task::spawn_blocking(move || {
            for target in &mut self.targets {
                target.kernel_version = generations.kernel_version_for(target);
            }
            self
        })
        .await
        .unwrap_or_else(|_| Self::unavailable())
    }

    fn unavailable() -> Self {
        Self {
            unavailable: true,
            ..Self::default()
        }
    }

    pub fn contains_build(&self, build: &Build) -> bool {
        self.targets
            .iter()
            .flat_map(|target| &target.builds)
            .any(|entry| entry.id == build.id && entry.store_path == build.store_path)
    }

    pub fn warns_about_switch(&self, target: &Path) -> bool {
        self.switch_boot_target
            .as_deref()
            .is_some_and(|boot| boot != target)
    }

    #[cfg(test)]
    pub(crate) fn with_switch_boot_target_for_test(mut self, target: impl Into<PathBuf>) -> Self {
        self.switch_boot_target = Some(target.into());
        self
    }
}

#[derive(Clone)]
pub struct Target {
    pub store_path: PathBuf,
    pub kernel_version: Option<String>,
    pub builds: Vec<Build>,
    pub system: SystemTarget,
}

impl Target {
    fn new(store_path: &Path) -> Self {
        Self {
            store_path: store_path.to_owned(),
            kernel_version: None,
            builds: Vec::new(),
            system: SystemTarget::default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuickRollback {
    pub target: PathBuf,
    previous_operation: DateTime<Utc>,
}

#[cfg(test)]
impl QuickRollback {
    pub(crate) fn for_test(target: impl Into<PathBuf>) -> Self {
        Self {
            target: target.into(),
            previous_operation: DateTime::UNIX_EPOCH,
        }
    }
}

pub(super) struct Session {
    directory: PathBuf,
    auto_roots: PathBuf,
    history: History,
    _lock: state::Lock,
}

impl Session {
    pub(super) fn open() -> io::Result<Self> {
        Self::open_in(&state_directory()?, Path::new(AUTO_ROOTS))
    }

    fn open_in(directory: &Path, auto_roots: &Path) -> io::Result<Self> {
        let lock = state::Lock::acquire(directory, "history.lock")?;
        let directory = fs::canonicalize(directory)?;
        let mut session = Self {
            history: History::default(),
            directory,
            auto_roots: auto_roots.to_owned(),
            _lock: lock,
        };
        session.history = load(&session.directory)?;
        if session.history.reconcile(&session.directory, auto_roots)? {
            session.save()?;
        }
        Ok(session)
    }

    fn save(&self) -> io::Result<()> {
        prepare_json(&self.directory, &self.history)?.persist(self.directory.join(HISTORY_FILE))?;
        File::open(&self.directory)?.sync_all()
    }

    pub(super) fn cached(&self, build: &Build) -> bool {
        self.history
            .builds
            .iter()
            .any(|entry| entry.id == build.id && entry.store_path == build.store_path)
    }

    pub(super) fn needs_pin(&self, mode: Mode, path: &Path) -> bool {
        (mode.activates()
            || !self
                .history
                .operations
                .iter()
                .any(|operation| operation.outcome == Outcome::Succeeded || operation.registered))
            && !self
                .history
                .builds
                .iter()
                .any(|build| build.store_path == path)
    }

    pub(super) fn start_build(
        &mut self,
        source: Source,
        head: Option<&str>,
    ) -> io::Result<PathBuf> {
        let (id, directory) = match self.reusable_build_id(&source)? {
            Some(id) => (id, None),
            None => {
                let builds = self.directory.join("builds");
                fs::create_dir_all(&builds)?;
                let prefix = build_directory_prefix(&source, head);
                let directory = tempfile::Builder::new()
                    .prefix(&prefix)
                    .tempdir_in(builds)?;
                let id = directory
                    .path()
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned();
                (id, Some(directory))
            }
        };
        let pending = PendingBuild {
            id,
            source,
            started_at: SystemTime::now().into(),
        };
        let root = self.directory.join(pending.gc_root()?);
        self.history.pending_build = Some(pending);
        self.save()?;
        if let Some(directory) = directory {
            let _ = directory.keep();
        }
        Ok(root)
    }

    fn reusable_build_id(&self, source: &Source) -> io::Result<Option<String>> {
        let Source::Built {
            revision: Some(revision),
            ..
        } = source
        else {
            return Ok(None);
        };
        let builds = self.history.builds.iter().rev().filter(|build| {
            matches!(&build.source, Source::Built { revision: Some(previous), .. } if previous == revision)
        });
        if builds.clone().next().is_none() {
            return Ok(None);
        }
        let roots = registered_roots(&self.auto_roots)?;
        for build in builds {
            if resolve_root(&self.directory.join(&build.gc_root), &roots)?.as_ref()
                == Some(&build.store_path)
            {
                return Ok(Some(build.id.clone()));
            }
        }
        Ok(None)
    }

    pub(super) fn discard_empty_build(&mut self) -> io::Result<()> {
        let Some(pending) = &self.history.pending_build else {
            return Ok(());
        };
        let root = self.directory.join(pending.gc_root()?);
        match fs::remove_dir(root.parent().expect("a build root has a directory")) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::DirectoryNotEmpty => return Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        self.history.pending_build = None;
        self.save()
    }

    pub(super) fn finish_build(&mut self, expected: &Path) -> io::Result<Build> {
        let gc_root = self
            .history
            .pending_build
            .as_ref()
            .expect("build in progress")
            .gc_root()?;
        let roots = registered_roots(&self.auto_roots)?;
        if resolve_root(&self.directory.join(&gc_root), &roots)?.as_deref() != Some(expected) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "missing build GC root",
            ));
        }
        let pending = self
            .history
            .pending_build
            .take()
            .expect("build in progress");
        let build = pending.complete(gc_root, expected.to_owned(), SystemTime::now().into());
        self.history.builds.retain(|entry| entry.id != build.id);
        self.history.builds.push(build.clone());
        self.save()?;
        Ok(build)
    }

    pub(super) fn start_operation(
        &mut self,
        mode: Mode,
        target: &Path,
        current: Option<PathBuf>,
    ) -> io::Result<()> {
        self.history.operations.push(Operation {
            mode: mode.into(),
            target: target.to_owned(),
            started_at: SystemTime::now().into(),
            previous_active: current.filter(|_| mode.activates()),
            active_after: None,
            registered: false,
            outcome: Outcome::Pending,
        });
        self.save()
    }

    pub(super) fn registered(&mut self) -> io::Result<()> {
        self.history
            .operations
            .last_mut()
            .expect("operation in progress")
            .registered = true;
        self.save()
    }

    pub(super) fn finish_operation(
        &mut self,
        outcome: Outcome,
        active_after: Option<PathBuf>,
    ) -> io::Result<()> {
        let operation = self
            .history
            .operations
            .last_mut()
            .expect("operation in progress");
        operation.outcome = outcome;
        operation.active_after = active_after;
        self.save()
    }

    pub(super) fn snapshot(&self) -> Snapshot {
        self.history.snapshot()
    }
}

impl History {
    fn reconcile(&mut self, directory: &Path, auto_roots: &Path) -> io::Result<bool> {
        let mut changed = false;
        if self.pending_build.is_some() || !self.builds.is_empty() {
            let roots = registered_roots(auto_roots)?;
            let original_count = self.builds.len();
            let mut retained = Vec::with_capacity(original_count);
            for build in self.builds.drain(..) {
                let gc_root = result_link(&build.id)?;
                if gc_root == build.gc_root
                    && resolve_root(&directory.join(gc_root), &roots)?.as_ref()
                        == Some(&build.store_path)
                {
                    retained.push(build);
                }
            }
            self.builds = retained;
            changed = self.builds.len() != original_count;

            if let Some(pending) = self.pending_build.take() {
                let gc_root = pending.gc_root()?;
                let root = directory.join(&gc_root);
                // A reused link that still points to the old result does not prove the rebuild finished.
                if !self.builds.iter().any(|build| build.id == pending.id)
                    && let Some(store_path) = resolve_root(&root, &roots)?
                {
                    let time = fs::symlink_metadata(&root)
                        .and_then(|metadata| metadata.modified())
                        .map_or(pending.started_at, DateTime::from);
                    self.builds
                        .push(pending.complete(gc_root, store_path, time));
                }
                changed = true;
            }
        }
        for operation in &mut self.operations {
            if operation.outcome == Outcome::Pending {
                operation.outcome = Outcome::Interrupted;
                changed = true;
            }
        }
        Ok(changed)
    }

    fn snapshot(&self) -> Snapshot {
        let SystemState {
            targets,
            generation_dates,
            current,
            ..
        } = SystemState::read();
        let mut targets: BTreeMap<_, _> = targets
            .into_iter()
            .map(|(store_path, system)| {
                let target = Target {
                    system,
                    ..Target::new(&store_path)
                };
                (store_path, target)
            })
            .collect();
        for build in self.builds.iter().rev() {
            if targets.contains_key(&build.store_path) || system_script(&build.store_path).is_ok() {
                add_target(&mut targets, &build.store_path)
                    .builds
                    .push(build.clone());
            }
        }
        let quick_rollback = self.quick_rollback(current.as_deref(), &targets);
        let switch_boot_target = self
            .operations
            .iter()
            .rev()
            .find(|operation| operation.registered)
            .filter(|operation| {
                operation.mode == ApplyMode::Switch
                    && targets
                        .get(&operation.target)
                        .is_some_and(|target| target.system.profile_selected)
            })
            .or_else(|| {
                self.last_activation().filter(|operation| {
                    operation.mode == ApplyMode::Switch
                        && Some(operation.target.as_path()) == current.as_deref()
                })
            })
            .map(|operation| operation.target.clone());
        let mut targets: Vec<_> = targets.into_values().collect();
        let generation_dates = generation_dates
            .into_iter()
            .map(|(number, date)| (number, DateTime::from(date)))
            .collect();
        sort_targets(&mut targets, &generation_dates);
        Snapshot {
            targets,
            generation_dates,
            quick_rollback,
            unavailable: false,
            switch_boot_target,
        }
    }

    fn last_activation(&self) -> Option<&Operation> {
        self.operations.iter().rev().find(|operation| {
            operation.mode != ApplyMode::Boot
                && operation.previous_active.as_ref() != Some(&operation.target)
                && (operation.outcome == Outcome::Succeeded
                    || matches!(operation.outcome, Outcome::Failed | Outcome::Interrupted)
                        && operation.active_after.as_ref() == Some(&operation.target))
        })
    }

    fn quick_rollback(
        &self,
        current: Option<&Path>,
        targets: &BTreeMap<PathBuf, Target>,
    ) -> Option<QuickRollback> {
        let latest = self.last_activation()?;
        let previous = latest.previous_active.as_ref()?;
        (current == Some(&latest.target) && targets.contains_key(previous)).then(|| QuickRollback {
            target: previous.clone(),
            previous_operation: latest.started_at,
        })
    }
}

fn sort_targets(targets: &mut [Target], generation_dates: &BTreeMap<u64, DateTime<Utc>>) {
    targets.sort_by_key(|target| {
        let generation = target.system.generations.first().copied();
        let date = match generation {
            Some(number) => generation_dates.get(&number).copied(),
            None => target.builds.first().and_then(|build| match build.source {
                Source::Built { .. } => build.built_at,
                Source::Imported { discovered_at } => Some(discovered_at),
            }),
        };
        Reverse((target.system.active, date, generation))
    });
}

pub async fn snapshot() -> Snapshot {
    tokio::task::spawn_blocking(read_snapshot)
        .await
        .unwrap_or_else(|_| Snapshot::unavailable())
}

fn read_snapshot() -> Snapshot {
    match Session::open() {
        Ok(session) => session.snapshot(),
        Err(error) => {
            if error.kind() != io::ErrorKind::WouldBlock {
                eprintln!("nixos-manager: {error}");
            }
            Snapshot {
                unavailable: true,
                ..History::default().snapshot()
            }
        }
    }
}

fn add_target<'a>(targets: &'a mut BTreeMap<PathBuf, Target>, system: &Path) -> &'a mut Target {
    targets
        .entry(system.to_owned())
        .or_insert_with(|| Target::new(system))
}

fn load(directory: &Path) -> io::Result<History> {
    let history = read_json::<History>(&directory.join(HISTORY_FILE))?.unwrap_or_default();
    if history.version != VERSION {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "unsupported build history version",
        ));
    }
    Ok(history)
}

fn build_directory_prefix(source: &Source, head: Option<&str>) -> String {
    let Source::Built { branch, revision } = source else {
        return "gen-imported-".into();
    };
    let branch = branch.as_deref().unwrap_or("detached");
    let branch: String = branch[..branch.floor_char_boundary(80)]
        .chars()
        .map(|character| {
            if valid_build_id_character(character) {
                character
            } else {
                '-'
            }
        })
        .collect();
    let branch = if branch.trim_matches('-').is_empty() {
        "unknown"
    } else {
        &branch
    };
    let commit = revision
        .as_deref()
        .or(head)
        .filter(|commit| !commit.is_empty() && commit.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .map(|commit| commit.get(..8).unwrap_or(commit))
        .unwrap_or("unknown");
    format!("gen-{branch}-{commit}-")
}

fn valid_build_id_character(character: char) -> bool {
    character.is_alphanumeric() || matches!(character, '-' | '_' | '.')
}

fn result_link(id: &str) -> io::Result<PathBuf> {
    if id
        .strip_prefix("gen-")
        .is_some_and(|suffix| !suffix.is_empty() && suffix.chars().all(valid_build_id_character))
    {
        Ok(Path::new("builds").join(id).join("result"))
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid build ID",
        ))
    }
}

fn registered_roots(directory: &Path) -> io::Result<HashSet<PathBuf>> {
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(HashSet::new()),
        Err(error) => return Err(error),
    };
    let mut roots = HashSet::new();
    for entry in entries {
        match fs::read_link(entry?.path()) {
            Ok(link) if link.is_absolute() => {
                roots.insert(link);
            }
            Ok(_) => {}
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::InvalidInput
                ) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(roots)
}

fn resolve_root(root: &Path, roots: &HashSet<PathBuf>) -> io::Result<Option<PathBuf>> {
    if !roots.contains(root) {
        return Ok(None);
    }
    let resolved = fs::read_link(root).and_then(|link| fs::canonicalize(root.with_file_name(link)));
    match resolved {
        Ok(path) => Ok(Some(path)),
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound
                    | io::ErrorKind::InvalidInput
                    | io::ErrorKind::NotADirectory
            ) || error.raw_os_error() == Some(rustix::io::Errno::LOOP.raw_os_error()) =>
        {
            Ok(None)
        }
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests;
