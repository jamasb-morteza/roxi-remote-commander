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
