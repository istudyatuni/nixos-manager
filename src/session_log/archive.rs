use std::{
    fs::{self, File},
    io::{self, BufRead, BufReader},
    path::{Path, PathBuf},
};

use chrono::{DateTime, Utc};

use super::{CommandFailure, History, SessionLocation, directory, remove_session_if};
use crate::{
    command_runner::{COMMAND_PROMPT, LogLine},
    config::read_json,
};

#[derive(Clone)]
pub struct Session {
    history_path: PathBuf,
    pub datetime: DateTime<Utc>,
    pub actions: usize,
    pub errors: usize,
}

pub fn list(current: Option<&SessionLocation>) -> io::Result<Vec<Session>> {
    let directory = current.map_or_else(directory, |location| Ok(location.directory.clone()))?;
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut sessions = Vec::new();
    for entry in entries {
        let entry = entry?;
        let history_path = entry.path();
        if current.and_then(|location| location.history_path.get()) == Some(&history_path)
            || history_path.extension().is_none_or(|ext| ext != "json")
            || !entry.file_type().is_ok_and(|kind| kind.is_file())
            || !is_log_file(&history_path.with_extension("log"))
        {
            continue;
        }
        if let Ok(Some(history)) = read_json::<History>(&history_path) {
            sessions.push(Session {
                history_path,
                datetime: history.datetime,
                actions: history.actions_history.len(),
                errors: history
                    .actions_history
                    .iter()
                    .filter(|action| action.failed)
                    .count(),
            });
        }
    }
    sessions.sort_unstable_by(|a, b| {
        b.datetime
            .cmp(&a.datetime)
            .then_with(|| a.history_path.cmp(&b.history_path))
    });
    Ok(sessions)
}

impl Session {
    pub fn same_file(&self, other: &Self) -> bool {
        self.history_path == other.history_path
    }

    pub fn remove(&self) -> io::Result<()> {
        remove_session_if(&self.history_path, || true)
    }

    pub fn read(&self) -> io::Result<Vec<LogLine>> {
        let history = read_json::<History>(&self.history_path)?.ok_or(io::ErrorKind::NotFound)?;
        let mut ranges: Vec<_> = history
            .actions_history
            .into_iter()
            .filter(|action| action.failed)
            .flat_map(|action| action.log_lines)
            .collect();
        ranges.sort_unstable_by_key(|range| range.start);
        let mut ranges = ranges.into_iter().peekable();
        let failed = CommandFailure::default();
        failed.mark_failed();
        let path = self.history_path.with_extension("log");
        if !is_log_file(&path) {
            return Err(io::ErrorKind::NotFound.into());
        }
        let mut failed_through = 0;
        BufReader::new(File::open(path)?)
            .lines()
            .enumerate()
            .map(|(index, line)| {
                let text = line?;
                let number = index + 1;
                while let Some(range) = ranges.next_if(|range| range.start <= number) {
                    failed_through = failed_through.max(range.end);
                }
                Ok(LogLine {
                    is_command: text.starts_with(COMMAND_PROMPT),
                    text,
                    failure: (number <= failed_through).then(|| failed.clone()),
                })
            })
            .collect()
    }
}

fn is_log_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_file())
}

#[cfg(test)]
mod tests {
    use rustix::fs::{FlockOperation, flock};

    use super::{super::Files, *};

    #[test]
    fn removes_only_the_requested_unlocked_session() -> io::Result<()> {
        let directory = tempfile::tempdir()?;
        let datetime = "2000-01-01T00:00:00Z".parse().unwrap();
        let current_location = SessionLocation::new(directory.path().to_owned());
        let archive_location = SessionLocation::new(directory.path().to_owned());
        let current = Files::open(&current_location, History::new(datetime), None)?;
        let archived = Files::open(&archive_location, History::new(datetime), None)?;
        let sessions = list(Some(&current_location))?;
        let [session] = sessions.as_slice() else {
            panic!("expected one archived session");
        };
        let history_path = archived.history_path.clone();
        let log_path = history_path.with_extension("log");

        assert_eq!(
            session.remove().unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
        assert!(history_path.is_file());
        assert!(log_path.is_file());

        flock(archived.log.file.get_ref(), FlockOperation::Unlock)?;
        drop(archived);
        session.remove()?;
        session.remove()?;
        assert!(!log_path.exists());
        assert!(!history_path.exists());
        assert!(current.history_path.is_file());
        assert!(current.history_path.with_extension("log").is_file());
        assert!(list(Some(&current_location))?.is_empty());
        Ok(())
    }

    #[test]
    fn reads_complete_sessions_in_date_order_and_marks_failed_output() -> io::Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path();
        let log = "$ first\noutput\n$ second\nnormal output\nmore failed output\n";
        fs::write(path.join("a-new.log"), log)?;
        fs::write(path.join("z-old.log"), "old log\n")?;
        let old_history = r#"{"datetime":"2000-01-01T00:00:00Z","actions_history":[]}"#;
        fs::write(path.join("z-old.json"), old_history)?;
        fs::write(path.join("missing-log.json"), old_history)?;
        fs::write(path.join("current.json"), old_history)?;
        fs::write(path.join("current.log"), "live output\n")?;
        fs::write(path.join("broken.log"), "output\n")?;
        fs::write(path.join("broken.json"), "{")?;
        fs::write(
            path.join("a-new.json"),
            r#"{
            "datetime":"2000-01-02T00:00:00Z",
            "actions_history":[
                {"action":"clean","failed":true,"log_lines":[{"start":5,"end":5},{"start":1,"end":2}]},
                {"action":"activate","failed":true,"log_lines":[{"start":2,"end":2}]},
                {"action":"boot","failed":true,"failed_reason":"build_history_write_failed"},
                {"action":"build"}
            ]
        }"#,
        )?;

        let location = SessionLocation::new(path.to_owned());
        location
            .history_path
            .set(path.join("current.json"))
            .unwrap();
        let sessions = list(Some(&location))?;
        let [new, old] = &sessions[..] else {
            panic!("expected two complete logs");
        };
        assert_eq!((new.actions, old.actions), (4, 0));
        assert_eq!((new.errors, old.errors), (3, 0));
        assert!(new.datetime > old.datetime);
        let lines = new.read()?;
        assert!(lines.iter().map(|line| line.text.as_str()).eq(log.lines()));
        assert!(
            lines
                .iter()
                .map(|line| line.is_command)
                .eq([true, false, true, false, false])
        );
        assert!(
            lines
                .iter()
                .map(|line| line.failure.as_ref().is_some_and(CommandFailure::is_failed))
                .eq([true, true, false, false, true])
        );
        fs::remove_file(new.history_path.with_extension("log"))?;
        assert_eq!(new.read().err().unwrap().kind(), io::ErrorKind::NotFound);
        Ok(())
    }
}
