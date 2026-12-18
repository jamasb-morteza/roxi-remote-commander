use roxi_agent::{
    Error,
    filesystem::{Mutation, Workspace},
    jobs::mutation::LocalMutationOwner,
    journal::{JobIdentity, Journal, TerminalState},
    process::mutation_worker::MutationControl,
    profiles::Store,
};
use std::{fs, os::unix::fs::PermissionsExt, sync::Arc};
use uuid::Uuid;

fn identity() -> JobIdentity {
    JobIdentity {
        id: Uuid::new_v4(),
        project_id: Uuid::new_v4(),
        workspace_id: Uuid::new_v4(),
        actor_id: 1,
    }
}
fn write(path: &str, expected: Option<String>, content: &str) -> Mutation {
    Mutation::WriteFile {
        path: path.into(),
        expected_revision: expected,
        content: content.into(),
        mode: None,
    }
}

#[tokio::test]
#[ignore = "requires Linux Landlock ABI >=4, cgroup v2 and delegated user systemd"]
async fn isolated_mutation_has_durable_separate_receipts_and_no_replay() {
    let tmp = tempfile::tempdir_in("/tmp").unwrap();
    fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let root = tmp.path().join("workspace");
    fs::create_dir(&root).unwrap();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
    let sub = root.join("src");
    fs::create_dir(&sub).unwrap();
    fs::set_permissions(&sub, fs::Permissions::from_mode(0o700)).unwrap();
    let binary = tmp.path().join("agent");
    fs::copy(env!("CARGO_BIN_EXE_roxi-agent"), &binary).unwrap();
    fs::set_permissions(&binary, fs::Permissions::from_mode(0o700)).unwrap();
    let state = tmp.path().join("state");
    let store = Store::open(&state).unwrap();
    let profile = store.create("https://example.test", "Mutation QA").unwrap().id;
    let owner = LocalMutationOwner::new(store, &binary).unwrap();
    let job = identity();
    let op = write("src/file.txt", None, "سلام\nworld");
    let result = owner
        .execute(profile, job, &root, op.clone(), Arc::new(MutationControl::default()))
        .await
        .unwrap();
    assert_eq!(result.state, TerminalState::Succeeded, "{result:?}");
    assert_eq!(fs::read_to_string(sub.join("file.txt")).unwrap(), "سلام\nworld");
    assert!(!result.stdout.contains("world"));
    assert_eq!(owner.receipt(profile, job).await.unwrap(), Some(result));
    assert!(matches!(
        owner
            .execute(profile, job, &root, op, Arc::new(MutationControl::default()))
            .await,
        Err(Error::Conflict)
    ));
    let revision = Workspace::open(&root).unwrap().read("src/file.txt").unwrap().revision;
    let edited = identity();
    let edit = Mutation::EditFile {
        path: "src/file.txt".into(),
        expected_revision: Some(revision.clone()),
        old_text: "world".into(),
        new_text: "Roxi".into(),
        expected_replacements: None,
    };
    assert_eq!(
        owner
            .execute(profile, edited, &root, edit, Arc::new(MutationControl::default()))
            .await
            .unwrap()
            .state,
        TerminalState::Succeeded
    );
    assert_eq!(fs::read_to_string(sub.join("file.txt")).unwrap(), "سلام\nRoxi");
    let stale = identity();
    assert_eq!(
        owner
            .execute(
                profile,
                stale,
                &root,
                write("src/file.txt", Some(revision), "stale"),
                Arc::new(MutationControl::default())
            )
            .await
            .unwrap()
            .state,
        TerminalState::Failed
    );
    let cancel = Arc::new(MutationControl::default());
    cancel.cancel().unwrap();
    let cancelled = identity();
    assert_eq!(
        owner
            .execute(
                profile,
                cancelled,
                &root,
                write("src/cancel.txt", None, "never"),
                cancel
            )
            .await
            .unwrap()
            .state,
        TerminalState::Cancelled
    );
    assert!(!sub.join("cancel.txt").exists());
    for path in ["../outside", "src/../file", "src/.roxi-edit-hidden"] {
        assert!(
            owner
                .execute(
                    profile,
                    identity(),
                    &root,
                    write(path, None, "denied"),
                    Arc::new(MutationControl::default())
                )
                .await
                .is_err()
        );
    }
    let outside = tmp.path().join("outside");
    fs::write(&outside, "untouched").unwrap();
    std::os::unix::fs::symlink(&outside, sub.join("link")).unwrap();
    fs::hard_link(&outside, sub.join("hard")).unwrap();
    let digest = hex::encode(ring::digest::digest(&ring::digest::SHA256, b"untouched"));
    for path in ["src/link", "src/hard"] {
        assert_eq!(
            owner
                .execute(
                    profile,
                    identity(),
                    &root,
                    write(path, Some(digest.clone()), "denied"),
                    Arc::new(MutationControl::default())
                )
                .await
                .unwrap()
                .state,
            TerminalState::Failed
        );
    }
    assert_eq!(fs::read_to_string(&outside).unwrap(), "untouched");
    drop(owner);
    let store = Store::open(&state).unwrap();
    let read = Journal::open(&store.profile_dir(profile), profile).await.unwrap();
    assert!(read.receipt(job).await.unwrap().is_none());
    read.close().await;
    let journal = Journal::open_mutation(&store.profile_dir(profile), profile)
        .await
        .unwrap();
    assert!(journal.mutation_authorized(job).await.unwrap());
    assert!(journal.mutation_authorized(edited).await.unwrap());
    assert!(!journal.mutation_authorized(stale).await.unwrap());
    assert!(!journal.mutation_authorized(cancelled).await.unwrap());
    assert_eq!(journal.audit(job).await.unwrap().last().unwrap().1, "succeeded");
    assert_eq!(fs::read_dir(&sub).unwrap().count(), 3);
}

#[test]
fn managed_mutation_cli_requires_local_interactive_approval() {
    use roxi_agent::connections::managed_mutation::local_origin;
    use std::process::{Command, Stdio};
    assert!(local_origin("https://127.0.0.1:49191"));
    assert!(local_origin("https://localhost:49191"));
    for origin in [
        "https://example.test:49191",
        "https://localhost",
        "http://localhost:49191",
        "https://localhost:49191/path",
        "https://user@localhost:49191",
    ] {
        assert!(!local_origin(origin));
    }
    let tmp = tempfile::tempdir().unwrap();
    let state = tmp.path().join("not-created");
    let output = Command::new(env!("CARGO_BIN_EXE_roxi-agent"))
        .arg("run-managed-mutation")
        .arg(&state)
        .arg(Uuid::new_v4().to_string())
        .arg(Uuid::new_v4().to_string())
        .arg(tmp.path())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(!state.exists());
}

#[tokio::test]
#[ignore = "requires real delegated systemd and Landlock"]
async fn isolated_directory_mutations_are_typed_bounded_and_no_overwrite() {
    let tmp = tempfile::tempdir_in("/tmp").unwrap();
    fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let root = tmp.path().join("workspace");
    fs::create_dir(&root).unwrap();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
    fs::create_dir(root.join("src")).unwrap();
    fs::set_permissions(root.join("src"), fs::Permissions::from_mode(0o700)).unwrap();
    let binary = tmp.path().join("agent");
    fs::copy(env!("CARGO_BIN_EXE_roxi-agent"), &binary).unwrap();
    fs::set_permissions(&binary, fs::Permissions::from_mode(0o700)).unwrap();
    let state = tmp.path().join("state");
    let store = Store::open(&state).unwrap();
    let profile = store.create("https://example.test", "Directory QA").unwrap().id;
    let owner = LocalMutationOwner::new(store, &binary).unwrap();
    let create = |path: &str| Mutation::CreateDirectory {
        path: path.into(),
        recursive: None,
    };
    let rename = |path: &str, destination: &str| Mutation::Move {
        path: path.into(),
        destination: destination.into(),
    };
    let run = async |job, op| {
        owner
            .execute(profile, job, &root, op, Arc::new(MutationControl::default()))
            .await
    };
    let job = identity();
    let r = run(job, create("src/new")).await.unwrap();
    assert_eq!(r.state, TerminalState::Succeeded, "{r:?}");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&r.stdout).unwrap(),
        serde_json::json!({"kind":"created","path":"src/new"})
    );
    assert_eq!(
        fs::metadata(root.join("src/new")).unwrap().permissions().mode() & 0o777,
        0o700
    );
    assert_eq!(owner.receipt(profile, job).await.unwrap(), Some(r));
    assert!(run(job, create("src/new")).await.is_err());
    assert_eq!(
        run(identity(), create("src/new")).await.unwrap().state,
        TerminalState::Failed
    );
    let r = run(identity(), rename("src/new", "src/renamed")).await.unwrap();
    assert_eq!(r.state, TerminalState::Succeeded, "{r:?}");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&r.stdout).unwrap(),
        serde_json::json!({"kind":"moved","path":"src/new","destination":"src/renamed","entry_kind":"directory"})
    );
    assert!(!root.join("src/new").exists());
    fs::write(root.join("src/file"), "source").unwrap();
    fs::set_permissions(root.join("src/file"), fs::Permissions::from_mode(0o600)).unwrap();
    fs::write(root.join("src/existing"), "destination").unwrap();
    assert_eq!(
        run(identity(), rename("src/file", "src/existing")).await.unwrap().state,
        TerminalState::Failed
    );
    assert_eq!(fs::read_to_string(root.join("src/existing")).unwrap(), "destination");
    let r = run(identity(), rename("src/file", "src/moved")).await.unwrap();
    assert_eq!(r.state, TerminalState::Succeeded, "{r:?}");
    assert_eq!(fs::read_to_string(root.join("src/moved")).unwrap(), "source");
    fs::write(root.join("src/renamed/child"), "keep").unwrap();
    fs::set_permissions(root.join("src/renamed/child"), fs::Permissions::from_mode(0o600)).unwrap();
    fs::create_dir(root.join("target")).unwrap();
    fs::set_permissions(root.join("target"), fs::Permissions::from_mode(0o700)).unwrap();
    let r = run(identity(), rename("src/moved", "target/moved")).await.unwrap();
    assert_eq!(r.state, TerminalState::Succeeded, "{r:?}");
    assert_eq!(fs::read_to_string(root.join("target/moved")).unwrap(), "source");
    assert!(!root.join("src/moved").exists());
    let r = run(identity(), rename("src/renamed", "target/renamed")).await.unwrap();
    assert_eq!(r.state, TerminalState::Succeeded, "{r:?}");
    assert_eq!(fs::read_to_string(root.join("target/renamed/child")).unwrap(), "keep");
    assert!(!root.join("src/renamed").exists());
    // Move from nested source to ancestor, then back into a descendant parent.
    let r = run(identity(), rename("target/renamed", "renamed")).await.unwrap();
    assert_eq!(r.state, TerminalState::Succeeded, "{r:?}");
    let r = run(identity(), rename("renamed", "target/renamed")).await.unwrap();
    assert_eq!(r.state, TerminalState::Succeeded, "{r:?}");
    assert_eq!(fs::read_to_string(root.join("target/renamed/child")).unwrap(), "keep");

    let outside = tmp.path().join("outside");
    fs::write(&outside, "untouched").unwrap();
    std::os::unix::fs::symlink(&outside, root.join("src/link")).unwrap();
    fs::hard_link(&outside, root.join("src/hard")).unwrap();
    for path in ["src/link", "src/hard"] {
        assert_eq!(
            run(identity(), rename(path, "src/denied")).await.unwrap().state,
            TerminalState::Failed
        );
        assert!(!root.join("src/denied").exists());
    }
    for op in [
        rename("target/renamed", "target/renamed/child/moved"),
        rename("target/moved", "missing/other"),
        rename("src/moved", "src/../outside"),
        create("src/.roxi-edit-hidden"),
        create("missing/child"),
    ] {
        assert!(run(identity(), op).await.is_err());
    }
    let control = Arc::new(MutationControl::default());
    control.cancel().unwrap();
    assert_eq!(
        owner
            .execute(profile, identity(), &root, create("src/cancel"), control)
            .await
            .unwrap()
            .state,
        TerminalState::Cancelled
    );
    assert!(!root.join("src/cancel").exists());
    assert_eq!(fs::read_to_string(&outside).unwrap(), "untouched");
    assert_eq!(fs::read_to_string(root.join("target/renamed/child")).unwrap(), "keep");
    std::os::unix::fs::symlink(&outside, root.join("target/renamed/link")).unwrap();
    let r = run(identity(), rename("target/renamed", "src/denied")).await.unwrap();
    assert_eq!(r.state, TerminalState::Failed);
    fs::remove_file(root.join("target/renamed/link")).unwrap();
    fs::hard_link(&outside, root.join("target/renamed/hard")).unwrap();
    assert_eq!(
        run(identity(), rename("target/renamed", "src/denied"))
            .await
            .unwrap()
            .state,
        TerminalState::Failed
    );
    fs::remove_file(root.join("target/renamed/hard")).unwrap();
    fs::write(root.join("target/renamed/.roxi-edit-hidden"), "staging").unwrap();
    assert_eq!(
        run(identity(), rename("target/renamed", "src/denied"))
            .await
            .unwrap()
            .state,
        TerminalState::Failed
    );
    fs::remove_file(root.join("target/renamed/.roxi-edit-hidden")).unwrap();
    let mut deep = root.join("target/renamed");
    for _ in 0..17 {
        deep = deep.join("d");
        fs::create_dir(&deep).unwrap();
        fs::set_permissions(&deep, fs::Permissions::from_mode(0o700)).unwrap();
    }
    assert_eq!(
        run(identity(), rename("target/renamed", "src/denied"))
            .await
            .unwrap()
            .state,
        TerminalState::Failed
    );
    fs::remove_dir_all(root.join("target/renamed/d")).unwrap();
    let unsafe_child = root.join("target/renamed/writable");
    fs::write(&unsafe_child, "shared").unwrap();
    fs::set_permissions(&unsafe_child, fs::Permissions::from_mode(0o660)).unwrap();
    assert_eq!(
        run(identity(), rename("target/renamed", "src/denied"))
            .await
            .unwrap()
            .state,
        TerminalState::Failed
    );
    fs::remove_file(unsafe_child).unwrap();
    let control = Arc::new(MutationControl::default());
    control.cancel().unwrap();
    assert_eq!(
        owner
            .execute(
                profile,
                identity(),
                &root,
                rename("target/renamed", "src/cancelled"),
                control
            )
            .await
            .unwrap()
            .state,
        TerminalState::Cancelled
    );
    assert!(!root.join("src/cancelled").exists());
    std::os::unix::fs::symlink(&tmp.path(), root.join("escape-parent")).unwrap();
    assert!(
        run(identity(), rename("target/renamed", "escape-parent/escaped"))
            .await
            .is_err()
    );
    assert!(!tmp.path().join("escaped").exists());
    for i in 0..256 {
        let path = root.join(format!("target/renamed/item-{i}"));
        fs::write(&path, "").unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
    }
    assert_eq!(
        run(identity(), rename("target/renamed", "src/denied"))
            .await
            .unwrap()
            .state,
        TerminalState::Failed
    );
    assert!(!root.join("src/denied").exists());
    assert_eq!(fs::read_to_string(&outside).unwrap(), "untouched");
}
