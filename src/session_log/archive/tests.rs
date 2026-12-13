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
