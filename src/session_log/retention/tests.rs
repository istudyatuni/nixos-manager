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
fn uses_the_empty_retention_for_sessions_without_actions_even_if_they_have_output() -> io::Result<()>
{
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
