use std::os::unix::fs::symlink;

use super::*;

#[test]
fn rebuild_lock_rejects_a_second_run_independently_of_history() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let directory = temp.path().join("state");
    let auto_roots = temp.path().join("auto");
    let history = Session::open_in(&directory, &auto_roots)?;
    let first = state::Lock::for_rebuild(&directory)
        .ok()
        .expect("first run");
    drop(history);
    assert!(matches!(
        state::Lock::for_rebuild(&directory),
        Err(crate::rebuild::Error::RebuildBusy)
    ));
    drop(first);
    assert!(state::Lock::for_rebuild(&directory).is_ok());
    Ok(())
}

#[test]
fn history_uses_generation_kernel_versions_and_falls_back_to_unambiguous_modules() -> io::Result<()>
{
    let temp = tempfile::tempdir()?;
    let mut target = Target::new(temp.path());
    let modules = temp.path().join("kernel-modules/lib/modules");
    fs::create_dir_all(modules.join("6.1.1-custom"))?;
    let generations = generations::GenerationList::parse(
        br#"[
        {"generation":1,"kernelVersion":"6.1.2"},
        {"generation":3,"kernelVersion":"Unknown\n"},
        {"generation":2}
    ]"#,
    );
    assert_eq!(
        generations.kernel_version_for(&target).as_deref(),
        Some("6.1.1-custom")
    );
    target.system.generations = vec![3, 2, 1];
    assert_eq!(
        generations.kernel_version_for(&target).as_deref(),
        Some("6.1.2")
    );
    fs::create_dir(modules.join("6.1.3"))?;
    assert_eq!(
        generations::GenerationList::default().kernel_version_for(&target),
        None
    );
    Ok(())
}

fn build_source(branch: &str, revision: &str) -> Source {
    Source::Built {
        branch: Some(branch.into()),
        revision: Some(revision.into()),
    }
}

#[test]
fn shared_store_paths_sort_by_system_generation_alongside_app_builds() {
    let date = |day| DateTime::UNIX_EPOCH + chrono::Duration::days(day);
    let mut dates = BTreeMap::from([(1, date(1)), (2, date(2)), (3, date(3))]);
    let system = |number| {
        let mut target = Target::new(Path::new(&format!("system-{number}")));
        target.system.generations.push(number);
        target
    };
    let with_build = |mut target: Target, source, day| {
        let pending = PendingBuild {
            id: format!("gen-{day}"),
            source,
            started_at: date(day),
        };
        let root = pending.gc_root().unwrap();
        target
            .builds
            .push(pending.complete(root, target.store_path.clone(), date(day)));
        target
    };
    let mut active = system(0);
    active.system.active = true;
    let app = with_build(
        Target::new(Path::new("app")),
        build_source("main", "abc"),
        5,
    );
    let imported = with_build(
        Target::new(Path::new("imported")),
        Source::Imported {
            discovered_at: date(4),
        },
        4,
    );
    let shared = with_build(system(2), build_source("main", "def"), 7);
    let mut targets = [system(1), shared, app, system(3), active, imported];

    let mut sorted_paths = |dates: &BTreeMap<_, _>| {
        sort_targets(&mut targets, dates);
        targets.each_ref().map(|target| target.store_path.clone())
    };
    let app_first = [
        "system-0", "app", "imported", "system-3", "system-2", "system-1",
    ]
    .map(PathBuf::from);
    assert_eq!(sorted_paths(&dates), app_first);
    dates.insert(3, date(6));
    assert_eq!(
        sorted_paths(&dates),
        [
            "system-0", "system-3", "app", "imported", "system-2", "system-1"
        ]
        .map(PathBuf::from)
    );
    assert_eq!(sorted_paths(&BTreeMap::new()), app_first);
}

#[test]
fn new_build_roots_use_the_branch_and_commit_in_a_single_path_component() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let mut session = Session::open_in(temp.path(), &temp.path().join("auto"))?;
    let first = session.start_build(build_source("feature/обновление_v1.2", "0123456789"), None)?;
    let id = first
        .parent()
        .unwrap()
        .file_name()
        .unwrap()
        .to_str()
        .unwrap();
    let suffix = id
        .strip_prefix("gen-feature-обновление_v1.2-01234567-")
        .unwrap();
    assert!(!suffix.is_empty());
    assert!(suffix.bytes().all(|byte| byte.is_ascii_alphanumeric()));
    assert_eq!(first, session.directory.join(result_link(id)?));

    session.discard_empty_build()?;
    let dirty = session.start_build(
        Source::Built {
            branch: Some("main".into()),
            revision: None,
        },
        Some("fedcba9876"),
    )?;
    assert!(
        dirty
            .parent()
            .unwrap()
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("gen-main-fedcba98-")
    );
    let pending = session.history.pending_build.as_ref().unwrap();
    assert!(matches!(
        pending.source,
        Source::Built { revision: None, .. }
    ));

    let long_branch = "я".repeat(160);
    assert_eq!(
        build_directory_prefix(&build_source(&long_branch, "0123456789"), None),
        format!("gen-{}-01234567-", "я".repeat(40)),
    );
    assert_eq!(
        result_link("gen-Ab123")?,
        Path::new("builds/gen-Ab123/result")
    );
    assert!(result_link("gen-main/../../other").is_err());
    Ok(())
}

#[test]
fn failed_build_removes_only_an_empty_result_directory() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let state = temp.path().join("state");
    let auto_roots = temp.path().join("auto");
    let mut session = Session::open_in(&state, &auto_roots)?;

    let root = session.start_build(build_source("main", "0123456789"), None)?;
    let directory = root.parent().unwrap();
    assert!(directory.is_dir());
    session.discard_empty_build()?;
    assert!(!directory.exists());
    assert!(load(&state)?.pending_build.is_none());

    let root = session.start_build(build_source("main", "0123456789"), None)?;
    let extra = root.with_file_name("extra");
    fs::write(&extra, "keep")?;
    session.discard_empty_build()?;
    assert!(extra.is_file());

    fs::remove_file(extra)?;
    symlink(temp.path().join("missing-output"), &root)?;
    session.discard_empty_build()?;
    assert!(root.is_symlink());
    assert!(load(&state)?.pending_build.is_some());
    Ok(())
}

#[test]
fn registered_roots_recover_and_retain_builds_individually() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let state = temp.path().join("state");
    let auto_roots = temp.path().join("auto");
    let store_path = temp.path().join("system-output");
    fs::create_dir(&auto_roots)?;
    fs::create_dir(&store_path)?;

    let mut session = Session::open_in(&state, &auto_roots)?;
    let first_root = session.start_build(build_source("release", "0123456780"), None)?;
    symlink(&store_path, &first_root)?;
    let first_registration = auto_roots.join("first");
    symlink(&first_root, &first_registration)?;
    let first = session.finish_build(&store_path)?;
    assert!(first.built_at.is_some());

    let pending_root = session.start_build(build_source("release", "0123456789"), None)?;
    let pending_registration = auto_roots.join("pending");
    symlink(&store_path, &pending_root)?;
    symlink(&pending_root, &pending_registration)?;
    assert!(
        matches!(Session::open_in(&state, &auto_roots), Err(error) if error.kind() == io::ErrorKind::WouldBlock)
    );
    drop(session);

    let session = Session::open_in(&state, &auto_roots)?;
    assert_eq!(session.history.builds.len(), 2);
    assert!(session.history.pending_build.is_none());
    let recovered = &session.history.builds[1];
    assert!(
        matches!(&recovered.source, Source::Built { branch: Some(branch), revision: Some(revision) }
        if branch == "release" && revision == "0123456789")
    );
    assert!(recovered.built_at.is_some());
    drop(session);

    fs::remove_file(first_registration)?;
    let session = Session::open_in(&state, &auto_roots)?;
    assert_eq!(session.history.builds.len(), 1);
    assert!(!session.cached(&first));
    assert!(first_root.is_symlink());
    drop(session);

    fs::remove_file(pending_root)?;
    let session = Session::open_in(&state, &auto_roots)?;
    assert!(session.history.builds.is_empty());
    assert!(pending_registration.is_symlink());
    assert!(store_path.is_dir());
    Ok(())
}

#[test]
fn rebuilding_a_commit_updates_only_the_latest_legacy_entry() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let state = temp.path().join("state");
    let auto_roots = temp.path().join("auto");
    let store_path = temp.path().join("system-output");
    fs::create_dir(&auto_roots)?;
    fs::create_dir(&store_path)?;

    let mut session = Session::open_in(&state, &auto_roots)?;
    let first_root = session.start_build(build_source("release", "0123456780"), None)?;
    symlink(&store_path, &first_root)?;
    symlink(&first_root, auto_roots.join("first"))?;
    let first = session.finish_build(&store_path)?;
    let latest_root = session.start_build(build_source("release", "0123456789"), None)?;
    assert_ne!(first_root, latest_root);
    symlink(&store_path, &latest_root)?;
    symlink(&latest_root, auto_roots.join("latest"))?;
    let latest = session.finish_build(&store_path)?;
    // Recreate history written before deduplication.
    session.history.builds[0].source = build_source("release", "0123456789");
    session.history.builds[1].built_at = Some(DateTime::UNIX_EPOCH);
    session.save()?;
    drop(session);

    let mut session = Session::open_in(&state, &auto_roots)?;
    assert_eq!(session.history.builds.len(), 2);
    let root = session.start_build(build_source("main", "0123456789"), None)?;
    assert_eq!(root, latest_root);
    let rebuilt = session.finish_build(&store_path)?;
    assert_eq!(rebuilt.id, latest.id);
    assert!(rebuilt.built_at > Some(DateTime::UNIX_EPOCH));
    drop(session);

    let session = Session::open_in(&state, &auto_roots)?;
    let [older, updated] = session.history.builds.as_slice() else {
        panic!("expected two entries from the legacy history");
    };
    assert_eq!(older.id, first.id);
    assert_eq!(older.built_at, first.built_at);
    assert_eq!(updated.id, latest.id);
    assert_eq!(updated.built_at, rebuilt.built_at);
    assert!(
        matches!(&updated.source, Source::Built { branch: Some(branch), .. } if branch == "main")
    );
    Ok(())
}

#[test]
fn interrupted_rebuild_recovers_only_when_the_result_changes() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let state = temp.path().join("state");
    let auto_roots = temp.path().join("auto");
    let original = temp.path().join("original-output");
    let replacement = temp.path().join("replacement-output");
    fs::create_dir(&auto_roots)?;
    fs::create_dir(&original)?;
    fs::create_dir(&replacement)?;

    let mut session = Session::open_in(&state, &auto_roots)?;
    let root = session.start_build(build_source("release", "0123456789"), None)?;
    symlink(&original, &root)?;
    symlink(&root, auto_roots.join("result"))?;
    let first = session.finish_build(&original)?;
    assert_eq!(
        session.start_build(build_source("main", "0123456789"), None)?,
        root
    );
    drop(session);

    let mut session = Session::open_in(&state, &auto_roots)?;
    assert_eq!(session.history.builds.len(), 1);
    assert!(session.cached(&first));
    assert_eq!(session.history.builds[0].built_at, first.built_at);
    assert!(
        matches!(&session.history.builds[0].source, Source::Built { branch: Some(branch), .. } if branch == "release")
    );
    assert!(session.history.pending_build.is_none());
    assert_eq!(
        session.start_build(build_source("main", "0123456789"), None)?,
        root
    );
    fs::remove_file(&root)?;
    symlink(&replacement, &root)?;
    drop(session);

    let mut session = Session::open_in(&state, &auto_roots)?;
    assert_eq!(session.history.builds.len(), 1);
    let recovered = &session.history.builds[0];
    assert_eq!(recovered.id, first.id);
    assert_eq!(recovered.store_path, replacement);
    assert!(
        matches!(&recovered.source, Source::Built { branch: Some(branch), .. } if branch == "main")
    );
    assert!(session.history.pending_build.is_none());

    fs::remove_file(&root)?;
    assert_ne!(
        session.start_build(build_source("main", "0123456789"), None)?,
        root
    );
    Ok(())
}

#[test]
fn interrupted_switch_keeps_the_confirmed_registration() -> io::Result<()> {
    let state = tempfile::tempdir()?;
    let auto_roots = state.path().join("auto");
    let previous = PathBuf::from("/nix/store/previous");
    let mut session = Session::open_in(state.path(), &auto_roots)?;
    session.start_operation(
        Mode::BootAndActivate,
        Path::new("/nix/store/next"),
        Some(previous.clone()),
    )?;
    session.registered()?;
    drop(session);

    let session = Session::open_in(state.path(), &auto_roots)?;
    let operation = &session.history.operations[0];
    assert!(operation.registered);
    assert!(operation.outcome == Outcome::Interrupted);
    assert_eq!(operation.previous_active.as_ref(), Some(&previous));
    Ok(())
}

#[test]
fn quick_rollback_uses_the_previous_active_path_after_test_or_switch() -> io::Result<()> {
    for mode in [Mode::Activate, Mode::BootAndActivate] {
        let state = tempfile::tempdir()?;
        let mut session = Session::open_in(state.path(), &state.path().join("auto"))?;
        let a = PathBuf::from("/nix/store/active-before-application");
        let b = PathBuf::from("/nix/store/built-but-unused");
        let c = PathBuf::from("/nix/store/applied");
        let d = PathBuf::from("/nix/store/boot-only");
        let mut targets = BTreeMap::new();
        for path in [&a, &b, &c, &d] {
            add_target(&mut targets, path);
        }
        session.start_operation(Mode::Boot, &d, Some(a.clone()))?;
        session.finish_operation(Outcome::Succeeded, Some(a.clone()))?;
        assert!(session.history.quick_rollback(Some(&a), &targets).is_none());

        session.start_operation(mode, &c, Some(a.clone()))?;
        session.finish_operation(Outcome::Succeeded, Some(c.clone()))?;
        session.start_operation(Mode::Boot, &d, Some(c.clone()))?;
        session.finish_operation(Outcome::Succeeded, Some(c.clone()))?;
        assert_eq!(
            session
                .history
                .quick_rollback(Some(&c), &targets)
                .unwrap()
                .target,
            a
        );
        assert!(session.history.quick_rollback(Some(&d), &targets).is_none());
        targets.remove(&a);
        assert!(session.history.quick_rollback(Some(&c), &targets).is_none());
    }
    Ok(())
}

#[test]
fn discovers_profile_generations_and_independent_live_statuses() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let directory = temp.path();
    let saved = directory.join("saved-output");
    let active = directory.join("active-output");
    fs::create_dir(&saved)?;
    fs::create_dir(&active)?;
    symlink(&saved, directory.join("system-2-link"))?;
    symlink(&saved, directory.join("system-5-link"))?;
    symlink("system-2-link", directory.join("system"))?;
    symlink("missing", directory.join("system-9-link"))?;
    symlink(&active, directory.join("current-system"))?;
    symlink(&saved, directory.join("booted-system"))?;

    let discover = || {
        SystemState::discover(
            &directory.join("system"),
            &directory.join("current-system"),
            &directory.join("booted-system"),
            |path| fs::canonicalize(path).ok(),
        )
    };
    let system = discover();
    for number in [2, 5] {
        let link = directory.join(format!("system-{number}-link"));
        assert_eq!(
            system.generation_dates.get(&number).copied(),
            fs::symlink_metadata(link)?.created().ok()
        );
    }
    assert!(!system.generation_dates.contains_key(&9));
    let targets = system.targets;
    assert_eq!(system.current, Some(active.clone()));
    assert_eq!(targets.len(), 2);
    assert!(targets[&active].active);
    assert!(!targets[&active].booted);
    assert!(targets[&active].generations.is_empty());
    assert!(targets[&saved].booted);
    assert!(!targets[&saved].active);
    assert_eq!(targets[&saved].selected_generation, Some(2));
    assert_eq!(targets[&saved].generations, [5, 2]);

    fs::remove_file(directory.join("booted-system"))?;
    symlink(&active, directory.join("booted-system"))?;
    let targets = discover().targets;
    assert!(targets[&active].active && targets[&active].booted);
    Ok(())
}

#[test]
fn system_deletion_protects_the_profile_and_keeps_a_running_generation() -> io::Result<()> {
    use nixos_manager_apply_protocol::system::Generation;

    let temp = tempfile::tempdir()?;
    let directory = temp.path();
    let a = directory.join("output-a");
    let b = directory.join("output-b");
    fs::create_dir(&a)?;
    fs::create_dir(&b)?;
    for (number, build) in [(1, &a), (2, &b), (3, &a)] {
        symlink(build, directory.join(format!("system-{number}-link")))?;
    }
    let profile = directory.join("system");
    let current = directory.join("current-system");
    let booted = directory.join("booted-system");
    symlink("system-3-link", &profile)?;
    symlink(&a, &current)?;
    symlink(&a, &booted)?;
    let discover = || {
        SystemState::discover(&profile, &current, &booted, |path| {
            fs::canonicalize(path).ok()
        })
    };
    let old = Generation {
        number: 1,
        path: a.clone(),
    };
    let new = Generation {
        number: 3,
        path: a.clone(),
    };
    let wrong_path = Generation { number: 1, path: b };
    let system = discover();
    assert!(system.can_remove_generations(&[&old]));
    assert!(!system.can_remove_generations(&[&new]));
    assert!(!system.can_remove_generations(&[&wrong_path]));

    fs::remove_file(&profile)?;
    symlink("system-2-link", &profile)?;
    let system = discover();
    assert!(system.can_remove_generations(&[&old]));
    assert!(system.can_remove_generations(&[&new]));
    assert!(!system.can_remove_generations(&[&old, &new]));

    fs::remove_file(&profile)?;
    symlink(&a, &profile)?;
    let system = discover();
    assert!(!system.can_remove_generations(&[&old]));
    assert!(!system.can_remove_generations(&[&new]));
    Ok(())
}

#[test]
fn uses_live_activation_even_if_switch_reported_an_error() -> io::Result<()> {
    let state = tempfile::tempdir()?;
    let mut session = Session::open_in(state.path(), &state.path().join("auto"))?;
    let a = PathBuf::from("/nix/store/previous");
    let b = PathBuf::from("/nix/store/next");
    let mut targets = BTreeMap::new();
    add_target(&mut targets, &a);
    add_target(&mut targets, &b);

    session.start_operation(Mode::BootAndActivate, &b, Some(a.clone()))?;
    session.registered()?;
    session.finish_operation(Outcome::Failed, Some(a.clone()))?;
    assert!(session.history.quick_rollback(Some(&a), &targets).is_none());

    session.start_operation(Mode::BootAndActivate, &b, Some(a.clone()))?;
    session.registered()?;
    session.finish_operation(Outcome::Failed, Some(b.clone()))?;
    assert_eq!(
        session
            .history
            .quick_rollback(Some(&b), &targets)
            .unwrap()
            .target,
        a
    );
    Ok(())
}
