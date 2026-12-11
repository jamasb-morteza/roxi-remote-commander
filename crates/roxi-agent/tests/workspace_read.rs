use roxi_agent::filesystem::Workspace;
use std::{fs, os::unix::fs::symlink};
#[test]
fn confined_read_search_and_revision() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("workspace");
    fs::create_dir(&root).unwrap();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(root.join("src/main.rs"), "hello\nworld hello\n").unwrap();
    let ws = Workspace::open(&root).unwrap();
    let p = ws.read("src/main.rs").unwrap();
    assert_eq!(p.bytes, 18);
    assert_eq!(p.revision.len(), 64);
    let hits = ws.search(&["src/main.rs".into()], "hello").unwrap();
    assert_eq!(hits.hits.len(), 2);
    assert_eq!(hits.hits[1].line, 2);
    fs::write(root.join("src/main.rs"), "new").unwrap();
    assert_ne!(p.revision, ws.read("src/main.rs").unwrap().revision);
}
#[test]
fn escapes_links_special_files_and_bounds_are_rejected() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("workspace");
    fs::create_dir(&root).unwrap();
    let outside = temp.path().join("outside");
    fs::write(&outside, "fixture").unwrap();
    symlink(&outside, root.join("link")).unwrap();
    fs::hard_link(&outside, root.join("hard")).unwrap();
    symlink(temp.path(), root.join("dirlink")).unwrap();
    let ws = Workspace::open(&root).unwrap();
    for path in [
        "../outside",
        "/etc/passwd",
        "link",
        "hard",
        "dirlink/outside",
        ".",
        "a/../outside",
        "",
    ] {
        assert!(ws.read(path).is_err(), "{path}");
    }
    fs::write(root.join("large"), vec![b'a'; 1024 * 1024 + 1]).unwrap();
    assert!(ws.read("large").is_err());
    fs::write(root.join("binary"), [0xff]).unwrap();
    assert!(ws.read("binary").is_err());
    fs::write(root.join("many"), "match\n".repeat(300)).unwrap();
    let found = ws.search(&["many".into()], "match").unwrap();
    assert_eq!(found.hits.len(), 200);
    assert!(found.truncated);
    assert!(ws.search(&["many".into()], "").is_err());
}

#[test]
fn local_atomic_edit_is_revision_guarded_and_create_only_never_overwrites() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("workspace");
    fs::create_dir(&root).unwrap();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
    fs::create_dir(root.join("src")).unwrap();
    fs::set_permissions(root.join("src"), fs::Permissions::from_mode(0o700)).unwrap();
    let ws = Workspace::open(&root).unwrap();
    let first = ws.edit_local("src/a.txt", None, "first").unwrap();
    assert_eq!(ws.read("src/a.txt").unwrap().content, "first");
    assert!(ws.edit_local("src/a.txt", None, "no").is_err());
    let next = ws.edit_local("src/a.txt", Some(&first.revision), "second").unwrap();
    assert!(ws.edit_local("src/a.txt", Some(&first.revision), "stale").is_err());
    assert_eq!(ws.read("src/a.txt").unwrap().revision, next.revision);
    assert_eq!(fs::read_to_string(root.join("src/a.txt")).unwrap(), "second");
    assert_eq!(
        fs::metadata(root.join("src/a.txt")).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(fs::read_dir(root.join("src")).unwrap().count(), 1);
    let outside = tmp.path().join("outside");
    fs::write(&outside, "untouched").unwrap();
    symlink(&outside, root.join("link")).unwrap();
    assert!(ws.edit_local("link", None, "no").is_err());
    assert!(ws.edit_local("link", Some(&next.revision), "no").is_err());
    assert!(ws.edit_local("../outside", None, "no").is_err());
    fs::hard_link(&outside, root.join("hard")).unwrap();
    assert!(ws.edit_local("hard", Some(&next.revision), "no").is_err());
    assert_eq!(fs::read_to_string(&outside).unwrap(), "untouched");
    fs::set_permissions(root.join("src"), fs::Permissions::from_mode(0o777)).unwrap();
    assert!(ws.edit_local("src/b.txt", None, "no").is_err());
}

#[test]
fn cooperative_concurrent_replace_has_one_winner() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("workspace");
    fs::create_dir(&root).unwrap();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
    let ws = Workspace::open(&root).unwrap();
    let first = ws.edit_local("a", None, "initial").unwrap();
    let barrier = std::sync::Barrier::new(2);
    std::thread::scope(|s| {
        let a = s.spawn(|| {
            let w = Workspace::open(&root).unwrap();
            barrier.wait();
            w.edit_local("a", Some(&first.revision), "a")
        });
        let b = s.spawn(|| {
            let w = Workspace::open(&root).unwrap();
            barrier.wait();
            w.edit_local("a", Some(&first.revision), "b")
        });
        assert_ne!(a.join().unwrap().is_ok(), b.join().unwrap().is_ok());
    });
    assert!(["a", "b"].contains(&ws.read("a").unwrap().content.as_str()));
}

#[test]
fn typed_mutation_preserves_revision_and_rejects_ambiguous_edits() {
    use roxi_agent::{Error, filesystem::Mutation};
    let temp = tempfile::tempdir().unwrap();
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(temp.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let ws = Workspace::open(temp.path()).unwrap();
    let first = Mutation::WriteFile {
        path: "a.txt".into(),
        expected_revision: None,
        content: "سلام\nhello\n".into(),
    }
    .apply_local(&ws)
    .unwrap();
    let changed = Mutation::EditFile {
        path: "a.txt".into(),
        expected_revision: first.revision.clone(),
        old_text: "سلام".into(),
        new_text: "درود".into(),
    }
    .apply_local(&ws)
    .unwrap();
    assert_eq!(ws.read("a.txt").unwrap().content, "درود\nhello\n");
    assert_eq!(ws.read("a.txt").unwrap().revision, changed.revision);
    assert!(matches!(
        ws.replace_text_local("a.txt", &first.revision, "hello", "bye"),
        Err(Error::Conflict)
    ));
    assert!(matches!(
        ws.replace_text_local("a.txt", &changed.revision, "missing", "bye"),
        Err(Error::Conflict)
    ));
    assert!(ws.replace_text_local("a.txt", &changed.revision, "", "bye").is_err());
    let first = ws.edit_local("ambiguous", None, "aaa سلام سلام").unwrap();
    for old in ["aa", "سلام"] {
        assert!(matches!(
            ws.replace_text_local("ambiguous", &first.revision, old, "x"),
            Err(Error::Conflict)
        ));
    }
    assert_eq!(ws.read("ambiguous").unwrap().revision, first.revision);
    assert!(matches!(
        ws.replace_text_local("a.txt", &changed.revision, "hello", &"x".repeat(1024 * 1024)),
        Err(Error::Capacity)
    ));
    assert_eq!(ws.read("a.txt").unwrap().revision, changed.revision);
    assert!(
        serde_json::from_str::<Mutation>(r#"{"kind":"edit_file","path":"a","old_text":"a","new_text":"b"}"#).is_err()
    );
    assert!(
        serde_json::from_str::<Mutation>(
            r#"{"kind":"write_file","path":"a","expected_revision":null,"content":"a","root":"/"}"#
        )
        .is_err()
    );
}

#[test]
fn typed_local_cli_writes_and_edits_real_files_without_echoing_content() {
    use serde_json::{Value, json};
    use std::{
        io::Write,
        os::unix::fs::PermissionsExt,
        process::{Command, Stdio},
    };
    let temp = tempfile::tempdir().unwrap();
    fs::set_permissions(temp.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let run = |request: Value| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_roxi-agent"))
            .arg("mutate-file-local")
            .arg(temp.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(request.to_string().as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    };
    let create =
        run(json!({"kind":"write_file","path":"file.txt","expected_revision":null,"content":"private fixture"}));
    assert!(create.status.success());
    assert!(!String::from_utf8_lossy(&create.stdout).contains("private fixture"));
    let receipt: Value = serde_json::from_slice(&create.stdout).unwrap();
    let revision = receipt["revision"].as_str().unwrap();
    let edit = run(
        json!({"kind":"edit_file","path":"file.txt","expected_revision":revision,"old_text":"private","new_text":"updated"}),
    );
    assert!(edit.status.success());
    assert_eq!(
        fs::read_to_string(temp.path().join("file.txt")).unwrap(),
        "updated fixture"
    );
    let conflict = run(json!({"kind":"write_file","path":"file.txt","expected_revision":revision,"content":"stale"}));
    assert!(!conflict.status.success());
    assert_eq!(
        fs::read_to_string(temp.path().join("file.txt")).unwrap(),
        "updated fixture"
    );
    let oversized = run(json!({"kind":"write_file","path":"large.txt","content":"a".repeat(16384)}));
    assert!(!oversized.status.success());
    assert!(!temp.path().join("large.txt").exists());
    assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 1);
}

#[test]
fn bounded_directory_listing_never_follows_links_or_exposes_staging() {
    use roxi_agent::filesystem::{EntryKind, MAX_DIRECTORY_ENTRIES};
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("workspace");
    fs::create_dir(&root).unwrap();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(root.join("src/hello"), "not returned").unwrap();
    fs::write(root.join("file"), "secret contents").unwrap();
    fs::write(root.join(".roxi-edit-hidden"), "hidden").unwrap();
    fs::write(temp.path().join("outside"), "outside").unwrap();
    std::os::unix::fs::symlink(temp.path(), root.join("escape")).unwrap();
    fs::hard_link(temp.path().join("outside"), root.join("hard")).unwrap();
    let ws = Workspace::open(&root).unwrap();
    let listing = ws.list_directory(".").unwrap();
    assert!(listing.truncated);
    assert_eq!(
        listing
            .entries
            .iter()
            .map(|e| (e.name.as_str(), e.kind))
            .collect::<Vec<_>>(),
        vec![("file", EntryKind::File), ("src", EntryKind::Directory)]
    );
    assert!(!serde_json::to_string(&listing).unwrap().contains("secret contents"));
    assert_eq!(ws.list_directory("src").unwrap().entries[0].name, "hello");
    for path in ["../", "/", "escape", "file", "src/../src", ".roxi-edit-hidden", "./src"] {
        assert!(ws.list_directory(path).is_err(), "{path}");
    }
    for i in 0..200 {
        fs::write(root.join(format!("entry-{i}")), "").unwrap();
    }
    let listing = ws.list_directory(".").unwrap();
    assert_eq!(listing.entries.len(), MAX_DIRECTORY_ENTRIES);
    assert!(listing.truncated);
}
