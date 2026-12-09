use std::{fs::OpenOptions, io, os::unix::fs::OpenOptionsExt, path::Path};

use chrono::{DateTime, TimeDelta, Utc};
use rustix::fs::{FlockOperation, flock};

use super::{History, directory, remove_session_if};
use crate::config::{LogRetention, prepare_json, read_json};

pub fn clean(retention: LogRetention, empty_retention: LogRetention) -> io::Result<()> {
    if retention == LogRetention::Forever && empty_retention == LogRetention::Forever {
        return Ok(());
    }
    clean_in(&directory()?, retention, empty_retention, Utc::now())
}

fn max_age(retention: LogRetention) -> Option<TimeDelta> {
    let days = match retention {
        LogRetention::Disabled => 0,
        LogRetention::Day => 1,
        LogRetention::Week => 7,
        LogRetention::Month => 30,
        LogRetention::Year => 365,
        LogRetention::Custom(days) => i64::from(days.get()),
        LogRetention::Forever => return None,
    };
    Some(TimeDelta::days(days))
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

#[cfg(test)]
mod tests {
    use std::fs::{self, File};

    use super::super::{Files, SessionLocation, SessionLog};
    use super::*;
    use crate::config::Config;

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
        let location = SessionLocation::new(directory.to_owned());
        let active = Files::open(&location, History::new(now - TimeDelta::days(45)), None)?;
        let active_history = active.history_path.clone();
        let active_log = active_history.with_extension("log");
        fs::write(directory.join("other.json"), r#"{"actions_history":[]}"#)?;
        fs::write(directory.join("other.log"), "unrelated file")?;
        clean_in(directory, LogRetention::Forever, LogRetention::Forever, now)?;
        assert!(directory.join("expired.log").exists());
        assert!(!directory.join(".last-cleanup").exists());

        let cleanup_lock = File::create(directory.join(".cleanup.lock"))?;
        flock(&cleanup_lock, FlockOperation::NonBlockingLockExclusive)?;
        clean_in(directory, LogRetention::Month, LogRetention::Month, now)?;
        assert!(directory.join("expired.log").exists());
        drop(cleanup_lock);

        clean_in(directory, LogRetention::Month, LogRetention::Month, now)?;
        for extension in ["json", "log"] {
            assert!(!directory.join("expired").with_extension(extension).exists());
            assert!(directory.join("recent").with_extension(extension).exists());
            assert!(active_history.with_extension(extension).exists());
            assert!(directory.join("other").with_extension(extension).exists());
        }

        flock(active.log.file.get_ref(), FlockOperation::Unlock)?;
        drop(active);
        clean_in(
            directory,
            LogRetention::Disabled,
            LogRetention::Forever,
            now + TimeDelta::hours(23),
        )?;
        assert!(directory.join("recent.log").exists());
        assert!(active_log.exists());
        assert!(active_history.exists());

        write_session(directory, "fresh", now + TimeDelta::days(1))?;
        clean_in(
            directory,
            LogRetention::Disabled,
            LogRetention::Forever,
            now + TimeDelta::days(1),
        )?;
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
        let config = Config {
            log_retention: LogRetention::Disabled,
            ..Config::default()
        };
        assert!(SessionLog::start(Some(&config))?.is_none());
        clean_in(&directory, LogRetention::Disabled, LogRetention::Day, now)?;
        assert!(!directory.exists());
        Ok(())
    }

    #[test]
    fn uses_the_empty_retention_for_sessions_without_actions_even_if_they_have_output()
    -> io::Result<()> {
        let temporary = tempfile::tempdir()?;
        let directory = temporary.path();
        let now = "2000-04-01T00:00:00Z".parse::<DateTime<Utc>>().unwrap();
        let yesterday = now - TimeDelta::days(1);
        write_session(directory, "expired", yesterday)?;
        write_session(directory, "recent", now - TimeDelta::hours(23))?;
        write_session(directory, "with-action", yesterday)?;
        fs::write(
            directory.join("with-action.json"),
            serde_json::json!({
                "datetime": yesterday,
                "actions_history": [{"action": "build", "failed": true}],
            })
            .to_string(),
        )?;

        clean_in(directory, LogRetention::Forever, LogRetention::Day, now)?;
        for extension in ["json", "log"] {
            assert!(!directory.join("expired").with_extension(extension).exists());
            assert!(directory.join("recent").with_extension(extension).exists());
            assert!(
                directory
                    .join("with-action")
                    .with_extension(extension)
                    .exists()
            );
        }

        clean_in(
            directory,
            LogRetention::Day,
            LogRetention::Forever,
            now + TimeDelta::days(1),
        )?;
        for extension in ["json", "log"] {
            assert!(directory.join("recent").with_extension(extension).exists());
            assert!(
                !directory
                    .join("with-action")
                    .with_extension(extension)
                    .exists()
            );
        }
        Ok(())
    }
}
