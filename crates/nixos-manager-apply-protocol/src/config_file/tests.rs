use super::*;
use std::os::unix::fs::symlink;

fn replacement(path: &Path) -> Replacement {
    Replacement {
        original: Snapshot::load(path).unwrap(),
        contents: "VALUE=new\n".into(),
    }
}

#[test]
fn writes_through_symlinks_and_preserves_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("target");
    let link = dir.path().join("link");
    fs::write(&target, "A=1").unwrap();
    fs::set_permissions(&target, fs::Permissions::from_mode(0o640)).unwrap();
    symlink("target", &link).unwrap();
    let before = target.metadata().unwrap();
    let request = replacement(&link);
    request.save(&link).unwrap();
    assert_eq!(fs::read_link(link).unwrap(), Path::new("target"));
    assert_eq!(fs::read_to_string(&target).unwrap(), request.contents);
    let after = target.metadata().unwrap();
    assert_eq!(
        (after.mode(), after.uid(), after.gid()),
        (before.mode(), before.uid(), before.gid())
    );
}

#[test]
fn never_overwrites_conflicting_edits_or_a_retargeted_link() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("target");
    let other = dir.path().join("other");
    let link = dir.path().join("link");
    fs::write(&target, "A=1").unwrap();
    fs::write(&other, "A=1").unwrap();
    symlink("target", &link).unwrap();
    let stale = replacement(&link);
    fs::write(&target, "A=updated").unwrap();
    assert!(matches!(stale.save(&link), Err(Error::Changed)));
    let stale = replacement(&link);
    fs::remove_file(&link).unwrap();
    symlink("other", &link).unwrap();
    assert!(matches!(stale.save(&link), Err(Error::Changed)));
    assert_eq!(fs::read_to_string(other).unwrap(), "A=1");
    assert_eq!(fs::read_to_string(target).unwrap(), "A=updated");
}

#[test]
fn creates_private_files_and_detects_concurrent_creation() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("new");
    let request = replacement(&path);
    assert!(request.original.contents.is_none());
    request.save(&path).unwrap();
    assert_eq!(path.metadata().unwrap().mode() & 0o777, 0o600);
    assert!(matches!(request.save(&path), Err(Error::Changed)));
}

#[test]
fn rejects_broken_links_and_directories() {
    let dir = tempfile::tempdir().unwrap();
    let link = dir.path().join("dangling");
    symlink("missing", &link).unwrap();
    assert!(Snapshot::load(&link).is_err());
    assert!(matches!(
        Snapshot::load(dir.path()),
        Err(Error::Unsupported)
    ));
}

#[test]
fn concurrent_saves_from_the_same_snapshot_have_one_winner() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config");
    fs::write(&path, "FIRST=true").unwrap();
    let request = replacement(&path);
    std::thread::scope(|s| {
        let saves = [
            s.spawn(|| request.save(&path)),
            s.spawn(|| request.save(&path)),
        ];
        let results = saves.map(|t| t.join().unwrap());
        assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
        assert_eq!(
            results
                .iter()
                .filter(|r| matches!(r, Err(Error::Changed)))
                .count(),
            1
        );
    });
}
