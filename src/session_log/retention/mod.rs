use std::{fs::OpenOptions, io, os::unix::fs::OpenOptionsExt, path::Path};

use chrono::{DateTime, TimeDelta, Utc};
use rustix::fs::{FlockOperation, flock};

use super::{History, directory, remove_session_if};
use crate::config::{LogRetention, prepare_json, read_json};

#[cfg(test)]
mod tests;

pub fn clean(retention: LogRetention, empty_retention: LogRetention) -> io::Result<()> {
    if retention == LogRetention::Forever && empty_retention == LogRetention::Forever {
        return Ok(());
    }
    clean_in(&directory()?, retention, empty_retention, Utc::now())
}

fn max_age(retention: LogRetention) -> Option<TimeDelta> {
    retention
        .days()
        .map(|days| TimeDelta::days(i64::from(days)))
}

fn clean_in(
    directory: &Path,
    retention: LogRetention,
    empty_retention: LogRetention,
    now: DateTime<Utc>,
) -> io::Result<()> {
    let age = max_age(retention);
    let empty_age = if retention == LogRetention::Disabled {
        age
    } else {
        max_age(empty_retention)
    };
    if age.is_none() && empty_age.is_none() {
        return Ok(());
    }

    let lock = match OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(directory.join(".cleanup.lock"))
    {
        Ok(lock) => lock,
        // With recording disabled, the logs directory may not exist yet.
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    match flock(&lock, FlockOperation::NonBlockingLockExclusive) {
        Ok(()) => {}
        Err(error) if error == rustix::io::Errno::WOULDBLOCK => return Ok(()),
        Err(error) => return Err(error.into()),
    }
    let marker = directory.join(".last-cleanup");
    if read_json::<DateTime<Utc>>(&marker)?.is_some_and(|last| now - last < TimeDelta::days(1)) {
        return Ok(());
    }

    for entry in directory.read_dir()? {
        let entry = entry?;
        let history_path = entry.path();
        if history_path.extension().is_none_or(|ext| ext != "json") || !entry.file_type()?.is_file()
        {
            continue;
        }
        let is_expired = || {
            let Ok(Some(session)) = read_json::<History>(&history_path) else {
                return false;
            };
            let max_age = if session.actions_history.is_empty() {
                empty_age
            } else {
                age
            };
            max_age.is_some_and(|age| age.is_zero() || now - session.datetime >= age)
        };
        if !is_expired() {
            continue;
        }
        // Check again under the lock because a closing session may have just recorded an action.
        match remove_session_if(&history_path, is_expired) {
            Ok(()) => {}
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::InvalidData
                ) => {}
            Err(error) => return Err(error),
        }
    }
    prepare_json(directory, &now)?.persist(marker)?;
    Ok(())
}
