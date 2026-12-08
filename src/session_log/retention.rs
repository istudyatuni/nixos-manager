use std::{
    fs::{self, OpenOptions},
    io,
    os::unix::fs::OpenOptionsExt,
    path::Path,
};

use chrono::{DateTime, TimeDelta, Utc};
use rustix::fs::{FlockOperation, flock};
use serde::Deserialize;

use super::directory;
use crate::config::{LogRetention, prepare_json, read_json};

pub fn clean(retention: LogRetention) -> io::Result<()> {
    if retention == LogRetention::Forever {
        return Ok(());
    }
    clean_in(&directory()?, retention, Utc::now())
}

fn clean_in(directory: &Path, retention: LogRetention, now: DateTime<Utc>) -> io::Result<()> {
    let days = match retention {
        LogRetention::Disabled => 0,
        LogRetention::Week => 7,
        LogRetention::Month => 30,
        LogRetention::Year => 365,
        LogRetention::Custom(days) => i64::from(days.get()),
        LogRetention::Forever => return Ok(()),
    };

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

    let age = TimeDelta::days(days);
    for entry in directory.read_dir()? {
        let entry = entry?;
        let history_path = entry.path();
        if history_path.extension().is_none_or(|ext| ext != "json") || !entry.file_type()?.is_file()
        {
            continue;
        }
        let Ok(Some(session)) = read_json::<SessionDate>(&history_path) else {
            continue;
        };
        if days == 0 || now - session.datetime >= age {
            remove_session(&history_path)?;
        }
    }
    prepare_json(directory, &now)?.persist(marker)?;
    Ok(())
}

#[derive(Deserialize)]
struct SessionDate {
    datetime: DateTime<Utc>,
}

fn remove_session(history_path: &Path) -> io::Result<()> {
    let log_path = history_path.with_extension("log");
    // Hold lock until both files are removed.
    let _session_lock = match fs::symlink_metadata(&log_path) {
        Ok(metadata) if !metadata.is_file() => return Ok(()),
        Ok(_) => {
            let log = OpenOptions::new().write(true).open(&log_path)?;
            match flock(&log, FlockOperation::NonBlockingLockExclusive) {
                Ok(()) => fs::remove_file(log_path)?,
                Err(error) if error == rustix::io::Errno::WOULDBLOCK => return Ok(()),
                Err(error) => return Err(error.into()),
            }
            Some(log)
        }
        // A previous cleanup may have removed the log before removing its metadata.
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    fs::remove_file(history_path)
}

#[cfg(test)]
mod tests {
    use std::fs::File;

    use super::*;

    fn write_session(directory: &Path, name: &str, datetime: DateTime<Utc>) -> io::Result<()> {
        fs::write(directory.join(name).with_extension("log"), "output\n")?;
        let history = serde_json::json!({ "datetime": datetime, "actions_history": [] });
        fs::write(
            directory.join(name).with_extension("json"),
            history.to_string(),
        )
    }

    #[test]
    fn cleans_expired_pairs_once_per_day_and_preserves_open_sessions() -> io::Result<()> {
        let temporary = tempfile::tempdir()?;
        let directory = temporary.path();
        let now = "2000-04-01T00:00:00Z".parse::<DateTime<Utc>>().unwrap();
        write_session(directory, "expired", now - TimeDelta::days(30))?;
        write_session(directory, "recent", now - TimeDelta::days(29))?;
        let active = super::super::Files::open(directory, now - TimeDelta::days(45))?;
        let active_history = active.history_path.clone();
        let active_log = active_history.with_extension("log");
        fs::write(directory.join("other.json"), r#"{"actions_history":[]}"#)?;
        fs::write(directory.join("other.log"), "unrelated file")?;
        clean_in(directory, LogRetention::Forever, now)?;
        assert!(directory.join("expired.log").exists());
        assert!(!directory.join(".last-cleanup").exists());

        let cleanup_lock = File::create(directory.join(".cleanup.lock"))?;
        flock(&cleanup_lock, FlockOperation::NonBlockingLockExclusive)?;
        clean_in(directory, LogRetention::Month, now)?;
        assert!(directory.join("expired.log").exists());
        drop(cleanup_lock);

        clean_in(directory, LogRetention::Month, now)?;
        for extension in ["json", "log"] {
            assert!(!directory.join("expired").with_extension(extension).exists());
            assert!(directory.join("recent").with_extension(extension).exists());
            assert!(active_history.with_extension(extension).exists());
            assert!(directory.join("other").with_extension(extension).exists());
        }

        drop(active);
        clean_in(
            directory,
            LogRetention::Disabled,
            now + TimeDelta::hours(23),
        )?;
        assert!(directory.join("recent.log").exists());
        assert!(active_log.exists());
        assert!(active_history.exists());

        write_session(directory, "fresh", now + TimeDelta::days(1))?;
        clean_in(directory, LogRetention::Disabled, now + TimeDelta::days(1))?;
        assert!(!active_log.exists());
        assert!(!active_history.exists());
        for name in ["recent", "fresh"] {
            assert!(!directory.join(name).with_extension("log").exists());
            assert!(!directory.join(name).with_extension("json").exists());
        }
        assert!(directory.join("other.log").exists());
        assert!(directory.join("other.json").exists());
        Ok(())
    }

    #[test]
    fn disabled_recording_does_not_create_a_session() -> io::Result<()> {
        let temporary = tempfile::tempdir()?;
        let directory = temporary.path().join("logs");
        let now = "2000-04-01T00:00:00Z".parse().unwrap();
        assert!(super::super::SessionLog::start(LogRetention::Disabled)?.is_none());
        clean_in(&directory, LogRetention::Disabled, now)?;
        assert!(!directory.exists());
        Ok(())
    }
}
