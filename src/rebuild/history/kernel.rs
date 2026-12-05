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

pub(super) async fn generation_versions(runner: &CommandRunner) -> BTreeMap<u64, String> {
    let mut command = Command::new("nixos-rebuild");
    command.args(["list-generations", "--json"]);
    match runner.output(&mut command).await {
        Ok(output) if output.status.success() => parse_versions(&output.stdout),
        _ => BTreeMap::new(),
    }
}

pub(super) fn parse_versions(json: &[u8]) -> BTreeMap<u64, String> {
    let generations: Vec<Generation> = serde_json::from_slice(json).unwrap_or_default();
    generations
        .into_iter()
        .filter_map(|entry| {
            let version = entry.kernel_version.as_deref()?.trim();
            (!version.is_empty() && !version.eq_ignore_ascii_case("unknown"))
                .then(|| (entry.generation, version.to_owned()))
        })
        .collect()
}

pub(super) fn version_for(target: &Target, versions: &BTreeMap<u64, String>) -> Option<String> {
    target
        .system
        .generations
        .iter()
        .find_map(|number| versions.get(number).cloned())
        .or_else(|| modules_version(&target.store_path))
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
