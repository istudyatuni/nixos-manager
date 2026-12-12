//! File replacement shared by the editor and its authorized writer.

use std::{
    collections::BTreeMap,
    ffi::{CStr, CString},
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::{
        fd::AsRawFd,
        unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt, fchown},
    },
    path::{Path, PathBuf},
};

use rustix::fs::{OFlags, XattrFlags, fgetxattr, flistxattr, fremovexattr, fsetxattr};
use serde::{Deserialize, Serialize};
use tempfile::NamedTempFile;

pub mod syntax;

pub const SAVE_CONFIG: &str = "save-config";
pub const CHANGED: u8 = 3;
pub const MANAGED: u8 = 4;
pub const UNSUPPORTED: u8 = 5;
pub const INVALID_ENV: u8 = 6;

#[derive(Clone, Serialize, Deserialize)]
pub struct Snapshot {
    pub target: PathBuf,
    pub contents: Option<String>,
    stamp: Option<Stamp>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stamp {
    device: u64,
    inode: u64,
    changed: (i64, i64),
}

impl Stamp {
    fn read(file: &File) -> io::Result<Self> {
        let metadata = file.metadata()?;
        Ok(Self {
            device: metadata.dev(),
            inode: metadata.ino(),
            changed: (metadata.ctime(), metadata.ctime_nsec()),
        })
    }
}

#[derive(Serialize, Deserialize)]
pub struct Replacement {
    pub original: Snapshot,
    pub contents: String,
}

#[derive(Debug)]
pub enum Error {
    Changed,
    Managed,
    Unsupported,
    InvalidEnv,
    Io(io::Error),
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

fn resolve(path: &Path) -> io::Result<PathBuf> {
    if !path.is_absolute() || path.file_name().is_none() {
        return Err(io::Error::from(io::ErrorKind::InvalidInput));
    }
    match fs::symlink_metadata(path) {
        Ok(_) => fs::canonicalize(path),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            Ok(fs::canonicalize(path.parent().unwrap())?.join(path.file_name().unwrap()))
        }
        Err(e) => Err(e),
    }
}

fn open_regular(path: &Path, write: bool) -> Result<Option<File>, Error> {
    match fs::symlink_metadata(path) {
        Ok(meta) if !meta.is_file() => return Err(Error::Unsupported),
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    }
    let file = match OpenOptions::new()
        .read(true)
        .write(write)
        .custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY).bits() as i32)
        .open(path)
    {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    if !file.metadata()?.is_file() {
        return Err(Error::Unsupported);
    }
    Ok(Some(file))
}

impl Snapshot {
    pub fn load(path: &Path) -> Result<Self, Error> {
        let target = resolve(path)?;
        let mut file = open_regular(&target, false)?;
        let stamp = file.as_ref().map(Stamp::read).transpose()?;
        let contents = if let Some(file) = &mut file {
            let mut contents = String::new();
            file.read_to_string(&mut contents)?;
            if Some(Stamp::read(file)?) != stamp {
                return Err(Error::Changed);
            }
            Some(contents)
        } else {
            None
        };
        Ok(Self {
            target,
            contents,
            stamp,
        })
    }
}

fn attributes(file: &File) -> io::Result<BTreeMap<CString, Vec<u8>>> {
    // linux limits both the name list and each attribute value to 64 KiB
    let mut buffer = vec![0; 65536];
    let size = match flistxattr(file, buffer.as_mut_slice()) {
        Ok(size) => size,
        Err(rustix::io::Errno::NOTSUP) => 0,
        Err(e) => return Err(e.into()),
    };
    let mut result = BTreeMap::new();
    for bytes in buffer[..size].split_inclusive(|b| *b == 0) {
        let name = CStr::from_bytes_with_nul(bytes).map_err(io::Error::other)?;
        let mut value = vec![0; 65536];
        let len = fgetxattr(file, name, value.as_mut_slice())?;
        value.truncate(len);
        result.insert(name.to_owned(), value);
    }
    Ok(result)
}

fn copy_metadata(source: &File, dest: &File) -> Result<(), Error> {
    let meta = source.metadata()?;
    let attrs = attributes(source)?;
    if meta.nlink() != 1 || meta.mode() & 0o6000 != 0 || attrs.contains_key(c"security.capability")
    {
        return Err(Error::Unsupported);
    }
    let previous = dest.metadata()?;
    if (previous.uid(), previous.gid()) != (meta.uid(), meta.gid()) {
        fchown(dest, Some(meta.uid()), Some(meta.gid()))?;
    }
    let inherited = attributes(dest)?;
    for name in inherited.keys().filter(|name| !attrs.contains_key(*name)) {
        fremovexattr(dest, name.as_c_str()).map_err(io::Error::from)?;
    }
    for (name, value) in attrs {
        if inherited.get(&name) != Some(&value) {
            fsetxattr(dest, name.as_c_str(), &value, XattrFlags::empty())
                .map_err(io::Error::from)?;
        }
    }
    dest.set_permissions(fs::Permissions::from_mode(meta.mode()))?;
    Ok(())
}

impl Replacement {
    pub fn into_snapshot(self, stamp: Option<Stamp>) -> Snapshot {
        Snapshot {
            target: self.original.target,
            contents: Some(self.contents),
            stamp,
        }
    }

    pub fn save(&self, path: &Path) -> Result<Option<Stamp>, Error> {
        if !syntax::supported(&self.contents)
            || !syntax::supported(self.original.contents.as_deref().unwrap_or_default())
        {
            return Err(Error::InvalidEnv);
        }
        let target = resolve(path)?;
        if target != self.original.target {
            return Err(Error::Changed);
        }
        if target.starts_with(crate::STORE) {
            return Err(Error::Managed);
        }
        let parent = target.parent().ok_or(Error::Unsupported)?;
        let directory = File::open(parent)?;
        directory.lock()?;
        // Anchor temporary files and the rename in the same open directory.
        let anchored = PathBuf::from(format!("/proc/self/fd/{}", directory.as_raw_fd()));
        let dest = anchored.join(target.file_name().ok_or(Error::Unsupported)?);
        let source = open_regular(&dest, true)?;
        if source.as_ref().map(Stamp::read).transpose()? != self.original.stamp {
            return Err(Error::Changed);
        }
        match (&source, &self.original.contents) {
            (Some(file), Some(expected)) => {
                let mut actual = Vec::new();
                file.take(expected.len() as u64 + 1)
                    .read_to_end(&mut actual)?;
                if actual != expected.as_bytes() {
                    return Err(Error::Changed);
                }
            }
            (None, None) => {}
            _ => return Err(Error::Changed),
        }
        let mut temp = NamedTempFile::new_in(&anchored)?;
        temp.write_all(self.contents.as_bytes())?;
        if let Some(file) = &source {
            copy_metadata(file, temp.as_file())?;
        }
        temp.as_file().sync_all()?;
        if resolve(path)? != target || fs::canonicalize(&anchored)? != parent {
            return Err(Error::Changed);
        }
        let saved = if source.is_some() {
            let current = open_regular(&dest, false)?.ok_or(Error::Changed)?;
            if Some(Stamp::read(&current)?) != self.original.stamp {
                return Err(Error::Changed);
            }
            temp.persist(dest).map_err(|e| e.error)?
        } else {
            temp.persist_noclobber(dest)
                .map_err(|e| match e.error.kind() {
                    io::ErrorKind::AlreadyExists => Error::Changed,
                    _ => Error::Io(e.error),
                })?
        };
        // the rename has committed even if metadata is unavailable
        Ok(Stamp::read(&saved).ok())
    }
}

#[cfg(test)]
mod tests;
