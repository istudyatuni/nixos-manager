use std::{collections::BTreeMap, fs, path::Path};

use serde::Deserialize;
use tokio::process::Command;

use super::Target;
use crate::command_runner::CommandRunner;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Generation {
    generation: u64,
    kernel_version: Option<String>,
}

#[derive(Default)]
pub(super) struct GenerationList {
    kernel_versions: BTreeMap<u64, String>,
}

impl GenerationList {
    pub async fn read(runner: &CommandRunner) -> Self {
        let mut command = Command::new("nixos-rebuild");
        command.args(["list-generations", "--json"]);
        match runner.output(&mut command).await {
            Ok(output) if output.status.success() => Self::parse(&output.stdout),
            _ => Self::default(),
        }
    }

    pub(super) fn parse(json: &[u8]) -> Self {
        let generations: Vec<Generation> = serde_json::from_slice(json).unwrap_or_default();
        let mut list = Self::default();
        for entry in generations {
            if let Some(version) = entry.kernel_version.as_deref().map(str::trim)
                && !version.is_empty()
                && !version.eq_ignore_ascii_case("unknown")
            {
                list.kernel_versions
                    .insert(entry.generation, version.to_owned());
            }
        }
        list
    }

    pub fn kernel_version_for(&self, target: &Target) -> Option<String> {
        target
            .system
            .generations
            .iter()
            .find_map(|number| self.kernel_versions.get(number).cloned())
            .or_else(|| modules_version(&target.store_path))
    }
}

fn modules_version(system: &Path) -> Option<String> {
    let mut version = None;
    for entry in fs::read_dir(system.join("kernel-modules/lib/modules")).ok()? {
        let entry = entry.ok()?;
        if fs::metadata(entry.path()).ok()?.is_dir() {
            if version.is_some() {
                return None;
            }
            version = Some(entry.file_name().into_string().ok()?);
        }
    }
    version
}
