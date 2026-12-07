use std::{
    env,
    fs::{self, File, OpenOptions},
    io,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

use rustix::fs::{FlockOperation, flock};

use super::Error;

pub(super) fn directory() -> io::Result<PathBuf> {
    let path = env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| env::home_dir().map(|home| home.join(".local/state")))
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no state directory"))?;
    Ok(path.join("nixos-manager"))
}

pub(super) struct Lock(File);

impl Lock {
    pub(super) fn acquire(directory: &Path, name: &str) -> io::Result<Self> {
        fs::create_dir_all(directory)?;
        let file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .mode(0o600)
            .open(directory.join(name))?;
        flock(&file, FlockOperation::NonBlockingLockExclusive)?;
        Ok(Self(file))
    }

    pub(super) fn for_rebuild(directory: &Path) -> Result<Self, Error> {
        Self::acquire(directory, "rebuild.lock").map_err(|error| {
            if error.kind() == io::ErrorKind::WouldBlock {
                Error::RebuildBusy
            } else {
                eprintln!("nixos-manager: {error}");
                Error::RebuildLock
            }
        })
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        // A subprocess forked by another thread can briefly inherit the file before exec.
        let _ = flock(&self.0, FlockOperation::Unlock);
    }
}
