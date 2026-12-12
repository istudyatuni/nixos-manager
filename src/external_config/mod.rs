use std::{io, path::PathBuf, process::Stdio, sync::Arc};

use nixos_manager_apply_protocol::config_file::{self, Error, Replacement, Snapshot, Stamp};
use tokio::io::AsyncWriteExt;

pub mod env;
pub mod history;
pub mod picker;

#[derive(Clone)]
pub struct Loaded {
    pub original: Arc<Snapshot>,
    pub document: Result<env::Document, usize>,
}

impl Loaded {
    fn new(snapshot: Snapshot) -> Self {
        let document = env::Document::parse(snapshot.contents.as_deref().unwrap_or_default());
        Self {
            original: Arc::new(snapshot),
            document,
        }
    }
}

#[derive(Clone)]
pub struct Saved {
    pub file: Loaded,
    pub recent: Option<Vec<String>>,
}

pub async fn open(path: PathBuf) -> Result<Loaded, &'static str> {
    tokio::task::spawn_blocking(move || {
        let snapshot = Snapshot::load(&path).map_err(|error| match error {
            Error::Io(e) if e.kind() == io::ErrorKind::PermissionDenied => "external-read-denied",
            Error::Io(e) if e.kind() == io::ErrorKind::InvalidData => "external-encoding",
            Error::Unsupported => "external-file-type",
            _ => "external-read-error",
        })?;
        Ok(Loaded::new(snapshot))
    })
    .await
    .map_err(|_| "external-read-error")?
}

pub async fn save(path: String, request: Replacement) -> Result<Loaded, &'static str> {
    let (path, request, result) = tokio::task::spawn_blocking(move || {
        let result = request.save(path.as_ref());
        (path, request, result)
    })
    .await
    .map_err(|_| "external-write-error")?;
    let stamp = match result {
        Ok(stamp) => stamp,
        Err(Error::Changed) => return Err("external-changed"),
        Err(Error::InvalidEnv) => return Err("external-invalid-env"),
        Err(Error::Managed) => return Err("external-managed"),
        Err(Error::Unsupported) => return Err("external-metadata"),
        Err(Error::Io(e)) if e.kind() == io::ErrorKind::PermissionDenied => {
            save_privileged(&path, &request).await?
        }
        Err(Error::Io(_)) => return Err("external-write-error"),
    };
    Ok(Loaded::new(request.into_snapshot(stamp)))
}

async fn save_privileged(path: &str, request: &Replacement) -> Result<Option<Stamp>, &'static str> {
    let mut command = crate::rebuild::helper_command(config_file::SAVE_CONFIG)
        .map_err(|_| "external-auth-error")?;
    let mut child = command
        .arg(path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "external-auth-error")?;
    let bytes = serde_json::to_vec(request).map_err(|_| "external-write-error")?;
    let mut stdin = child.stdin.take().ok_or("external-write-error")?;
    let sent = stdin.write_all(&bytes).await;
    drop(stdin);
    let output = child
        .wait_with_output()
        .await
        .map_err(|_| "external-write-error")?;
    match output.status.code() {
        Some(0) if sent.is_ok() => Ok(serde_json::from_slice(&output.stdout).ok()),
        Some(126 | 127) => Err("external-auth-error"),
        Some(code) if code == i32::from(config_file::INVALID_ENV) => Err("external-invalid-env"),
        Some(code) if code == i32::from(config_file::CHANGED) => Err("external-changed"),
        Some(code) if code == i32::from(config_file::MANAGED) => Err("external-managed"),
        Some(code) if code == i32::from(config_file::UNSUPPORTED) => Err("external-metadata"),
        _ => Err("external-write-error"),
    }
}

#[cfg(test)]
mod tests;
