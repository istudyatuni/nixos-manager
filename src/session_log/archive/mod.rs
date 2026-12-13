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

#[cfg(test)]
mod tests;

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
