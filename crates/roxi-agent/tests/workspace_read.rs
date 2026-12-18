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
        mode: None,
    }
    .apply_local(&ws)
    .unwrap();
    let changed = Mutation::EditFile {
        path: "a.txt".into(),
        expected_revision: Some(first.revision.clone()),
        old_text: "سلام".into(),
        new_text: "درود".into(),
        expected_replacements: None,
    }
    .apply_local(&ws)
    .unwrap();
    assert!(changed.snippet.as_deref().unwrap_or("").contains("درود"));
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
        serde_json::from_str::<Mutation>(r#"{"kind":"edit_file","path":"a","old_text":"a","new_text":"b"}"#).is_ok()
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
    let oversized = run(json!({"kind":"write_file","path":"large.txt","content":"a".repeat(65536)}));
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

#[test]
fn read_range_supports_offsets_length_and_negative_tail() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("workspace");
    fs::create_dir(&root).unwrap();
    let body = "line0\nline1\nline2\nline3\nline4\n";
    fs::write(root.join("log.txt"), body).unwrap();
    let ws = Workspace::open(&root).unwrap();
    let full = ws.read("log.txt").unwrap();

    let slice = ws.read_range("log.txt", Some(1), Some(2)).unwrap();
    assert_eq!(slice.content, "line1\nline2");
    assert_eq!(slice.revision, full.revision);
    assert_eq!(slice.bytes, full.bytes);
    assert_eq!(slice.total_lines, Some(5));
    assert_eq!(slice.start_line, Some(1));
    assert_eq!(slice.lines_returned, Some(2));
    assert_eq!(slice.has_more, Some(true));

    let tail = ws.read_range("log.txt", Some(-2), None).unwrap();
    assert_eq!(tail.content, "line3\nline4");
    assert_eq!(tail.start_line, Some(3));
    assert_eq!(tail.lines_returned, Some(2));
    assert_eq!(tail.has_more, Some(false));
    assert_eq!(tail.revision, full.revision);

    let past_end = ws.read_range("log.txt", Some(50), Some(10)).unwrap();
    assert_eq!(past_end.content, "");
    assert_eq!(past_end.lines_returned, Some(0));
    assert_eq!(past_end.has_more, Some(false));

    assert!(ws.read_range("log.txt", Some(-200_000), None).is_err());
    assert!(ws.read_range("log.txt", Some(0), Some(0)).is_err());
    assert!(ws.read_range("log.txt", Some(0), Some(20_000)).is_err());
}

#[test]
fn read_multiple_and_file_info_handle_errors_and_metadata_safely() {
    use roxi_agent::filesystem::EntryKind;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("workspace");
    fs::create_dir(&root).unwrap();
    fs::create_dir(root.join("sub")).unwrap();
    fs::write(root.join("a.txt"), "alpha\nbeta\n").unwrap();
    fs::write(root.join("b.txt"), "gamma").unwrap();
    fs::write(root.join("bin.dat"), [0xff, 0x00, 0xfe]).unwrap();
    let outside = temp.path().join("outside");
    fs::write(&outside, "secret").unwrap();
    symlink(&outside, root.join("link.txt")).unwrap();

    let ws = Workspace::open(&root).unwrap();
    let batch = ws
        .read_multiple(&["a.txt".into(), "missing.txt".into(), "link.txt".into(), "b.txt".into()])
        .unwrap();
    assert!(!batch.truncated);
    assert_eq!(batch.files.len(), 4);
    assert!(batch.files[0].ok);
    assert_eq!(batch.files[0].content.as_deref(), Some("alpha\nbeta\n"));
    assert!(!batch.files[1].ok);
    assert_eq!(batch.files[1].error.as_deref(), Some("not_found"));
    assert!(!batch.files[2].ok);
    assert_eq!(batch.files[2].error.as_deref(), Some("invalid_file"));
    assert!(batch.files[3].ok);
    assert_eq!(batch.files[3].content.as_deref(), Some("gamma"));
    assert!(ws.read_multiple(&[]).is_err());

    let root_info = ws.file_info(".").unwrap();
    assert_eq!(root_info.kind, EntryKind::Directory);
    assert!(root_info.revision.is_none());

    let dir_info = ws.file_info("sub").unwrap();
    assert_eq!(dir_info.kind, EntryKind::Directory);

    let text_info = ws.file_info("a.txt").unwrap();
    assert_eq!(text_info.kind, EntryKind::File);
    assert_eq!(text_info.bytes, 11);
    assert_eq!(text_info.is_utf8_text, Some(true));
    assert_eq!(text_info.line_count, Some(2));
    assert_eq!(
        text_info.revision.as_deref(),
        Some(ws.read("a.txt").unwrap().revision.as_str())
    );

    let bin_info = ws.file_info("bin.dat").unwrap();
    assert_eq!(bin_info.kind, EntryKind::File);
    assert_eq!(bin_info.bytes, 3);
    assert_eq!(bin_info.is_utf8_text, Some(false));
    assert_eq!(bin_info.line_count, None);
    assert!(bin_info.revision.is_some());

    assert!(ws.file_info("link.txt").is_err());
    assert!(ws.file_info("../outside").is_err());
}

#[test]
fn recursive_directory_listing_respects_depth_and_blocks_symlinks() {
    use roxi_agent::filesystem::EntryKind;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("workspace");
    fs::create_dir_all(root.join("a/b/c")).unwrap();
    fs::write(root.join("top.txt"), "top").unwrap();
    fs::write(root.join("a/mid.txt"), "mid").unwrap();
    fs::write(root.join("a/b/deep.txt"), "deep").unwrap();
    fs::write(root.join("a/b/c/too_deep.txt"), "too deep").unwrap();
    symlink(temp.path(), root.join("a/escape")).unwrap();

    let ws = Workspace::open(&root).unwrap();
    let d1 = ws.list_directory_with_depth(".", 1).unwrap();
    assert_eq!(
        d1.entries.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
        vec!["a", "top.txt"]
    );

    let d2 = ws.list_directory_with_depth(".", 2).unwrap();
    assert!(d2.truncated); // symlink skipped
    assert_eq!(
        d2.entries.iter().map(|e| (e.name.as_str(), e.kind)).collect::<Vec<_>>(),
        vec![
            ("a", EntryKind::Directory),
            ("a/b", EntryKind::Directory),
            ("a/mid.txt", EntryKind::File),
            ("top.txt", EntryKind::File),
        ]
    );

    let d3 = ws.list_directory_with_depth(".", 3).unwrap();
    assert!(d3.entries.iter().any(|e| e.name == "a/b/deep.txt"));
    assert!(d3.entries.iter().any(|e| e.name == "a/b/c"));
    assert!(!d3.entries.iter().any(|e| e.name == "a/b/c/too_deep.txt"));

    assert!(ws.list_directory_with_depth(".", 0).is_err());
    assert!(ws.list_directory_with_depth(".", 5).is_err());
}

#[test]
fn edit_file_supports_exact_expected_replacements() {
    use roxi_agent::{Error, filesystem::Mutation};
    use std::os::unix::fs::PermissionsExt;
    let temp = tempfile::tempdir().unwrap();
    fs::set_permissions(temp.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let ws = Workspace::open(temp.path()).unwrap();
    let created = ws.edit_local("multi.txt", None, "foo 1\nfoo 2\nfoo 3\n").unwrap();

    // Default (1) rejects multiple occurrences
    assert!(matches!(
        ws.replace_text_n_local("multi.txt", &created.revision, "foo", "bar", None),
        Err(Error::Conflict)
    ));
    // Wrong expected count conflicts
    assert!(matches!(
        ws.replace_text_n_local("multi.txt", &created.revision, "foo", "bar", Some(2)),
        Err(Error::Conflict)
    ));
    // Invalid counts rejected
    assert!(matches!(
        ws.replace_text_n_local("multi.txt", &created.revision, "foo", "bar", Some(0)),
        Err(Error::Invalid)
    ));
    assert!(matches!(
        ws.replace_text_n_local("multi.txt", &created.revision, "foo", "bar", Some(101)),
        Err(Error::Invalid)
    ));
    // Exact count succeeds via Mutation::EditFile
    let updated = Mutation::EditFile {
        path: "multi.txt".into(),
        expected_revision: Some(created.revision.clone()),
        old_text: "foo".into(),
        new_text: "bar".into(),
        expected_replacements: Some(3),
    }
    .apply_local(&ws)
    .unwrap();
    assert_eq!(ws.read("multi.txt").unwrap().content, "bar 1\nbar 2\nbar 3\n");
    assert_eq!(ws.read("multi.txt").unwrap().revision, updated.revision);
}

#[test]
fn recursive_search_supports_content_files_glob_ignore_case_and_pagination() {
    use roxi_agent::filesystem::SearchOptions;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("workspace");
    fs::create_dir_all(root.join("src/sub")).unwrap();
    fs::create_dir_all(root.join("node_modules/pkg")).unwrap();
    fs::write(
        root.join("src/lib.rs"),
        "fn Alpha() {}\nfn beta() {}\nfn alpha_two() {}\n",
    )
    .unwrap();
    fs::write(root.join("src/sub/mod.rs"), "pub fn ALPHA_THREE() {}\n").unwrap();
    fs::write(root.join("src/notes.md"), "alpha in markdown\n").unwrap();
    fs::write(root.join("node_modules/pkg/index.rs"), "alpha ignored\n").unwrap();
    let outside = temp.path().join("outside.rs");
    fs::write(&outside, "alpha outside\n").unwrap();
    symlink(&outside, root.join("src/link.rs")).unwrap();

    let ws = Workspace::open(&root).unwrap();
    // Content search across '.' with ignore_case + file_pattern + pagination
    let page1 = ws
        .search_with_options(
            &[".".into()],
            "alpha",
            &SearchOptions {
                search_type: Some("content"),
                ignore_case: true,
                file_pattern: Some("*.rs"),
                max_results: Some(2),
                offset: Some(0),
            },
        )
        .unwrap();
    assert_eq!(page1.hits.len(), 2);
    assert_eq!(page1.has_more, Some(true));
    assert!(page1.hits.iter().all(|h| h.path.ends_with(".rs")));
    assert!(!page1.hits.iter().any(|h| h.path.contains("node_modules")));

    let page2 = ws
        .search_with_options(
            &[".".into()],
            "alpha",
            &SearchOptions {
                search_type: Some("content"),
                ignore_case: true,
                file_pattern: Some("*.rs"),
                max_results: Some(2),
                offset: Some(2),
            },
        )
        .unwrap();
    assert_eq!(page2.hits.len(), 1);
    assert_eq!(page2.hits[0].path, "src/sub/mod.rs");
    assert_eq!(page2.has_more, Some(false));

    // File name search with glob
    let files = ws
        .search_with_options(
            &[".".into()],
            "*.rs",
            &SearchOptions {
                search_type: Some("files"),
                ignore_case: false,
                file_pattern: None,
                max_results: Some(10),
                offset: None,
            },
        )
        .unwrap();
    let found: Vec<&str> = files.hits.iter().map(|h| h.path.as_str()).collect();
    assert_eq!(found, vec!["src/lib.rs", "src/sub/mod.rs"]);
}

#[test]
fn write_append_and_recursive_create_directory_are_revision_guarded_and_idempotent() {
    use roxi_agent::{Error, filesystem::Mutation};
    use std::os::unix::fs::PermissionsExt;
    let temp = tempfile::tempdir().unwrap();
    fs::set_permissions(temp.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let ws = Workspace::open(temp.path()).unwrap();

    // Recursive mkdir creates nested parents and succeeds idempotently
    let created_dir = ws.create_directory_recursive_local("deep/nested/dir").unwrap();
    assert!(matches!(
        created_dir,
        roxi_agent::filesystem::DirectoryReceipt::Created { ref path } if path == "deep/nested/dir"
    ));
    assert!(temp.path().join("deep/nested/dir").is_dir());
    // Idempotent second call
    ws.create_directory_recursive_local("deep/nested/dir").unwrap();

    // Create file then append with revision guard
    let first = ws.edit_local("deep/nested/dir/log.txt", None, "part1\n").unwrap();
    let appended = Mutation::WriteFile {
        path: "deep/nested/dir/log.txt".into(),
        expected_revision: Some(first.revision.clone()),
        content: "part2\n".into(),
        mode: Some("append".into()),
    }
    .apply_local(&ws)
    .unwrap();
    assert_eq!(ws.read("deep/nested/dir/log.txt").unwrap().content, "part1\npart2\n");
    assert_eq!(ws.read("deep/nested/dir/log.txt").unwrap().revision, appended.revision);

    // Stale revision append fails with Conflict
    assert!(matches!(
        ws.append_local("deep/nested/dir/log.txt", &first.revision, "stale"),
        Err(Error::Conflict)
    ));
    // Recursive mkdir over an existing file fails with Conflict
    assert!(matches!(
        ws.create_directory_recursive_local("deep/nested/dir/log.txt/child"),
        Err(Error::Conflict)
    ));
}

#[test]
fn repo_brief_detects_stack_tree_git_and_readme_without_shell() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("repo");
    fs::create_dir_all(root.join("src")).unwrap();
    fs::create_dir_all(root.join("node_modules/ignored")).unwrap();
    fs::create_dir_all(root.join(".git/refs/heads")).unwrap();
    fs::write(root.join("Cargo.toml"), "[package]\nname = \"demo\"\n").unwrap();
    fs::write(root.join("tsconfig.json"), "{}").unwrap();
    fs::write(root.join("src/lib.rs"), "pub fn ok() {}\n").unwrap();
    fs::write(root.join("README.md"), "# Demo Repo\nLine two\n").unwrap();
    fs::write(root.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    fs::write(
        root.join(".git/refs/heads/main"),
        "0123456789abcdef0123456789abcdef01234567\n",
    )
    .unwrap();
    fs::write(root.join("node_modules/ignored/x.js"), "ignored").unwrap();

    let ws = Workspace::open(&root).unwrap();
    let brief = ws.repo_brief(".", 2).unwrap();
    assert!(brief.stack.contains(&"rust".to_string()));
    assert!(brief.stack.contains(&"typescript".to_string()));
    assert!(brief.manifests.contains(&"Cargo.toml".to_string()));
    assert!(brief.tree.contains(&"src/lib.rs".to_string()));
    assert!(
        !brief
            .tree
            .iter()
            .any(|p| p.contains("node_modules") || p.contains(".git"))
    );
    let git = brief.git.expect("git brief");
    assert_eq!(git.branch.as_deref(), Some("main"));
    assert_eq!(git.head_commit.as_deref(), Some("0123456789ab"));
    assert!(!git.detached);
    assert!(brief.readme_excerpt.as_deref().unwrap().contains("# Demo Repo"));
}

#[test]
fn apply_batch_edits_is_all_or_nothing_on_validation_and_supports_multi_file() {
    use roxi_agent::{
        Error,
        filesystem::{BatchEditSpec, Mutation},
    };
    use std::os::unix::fs::PermissionsExt;
    let temp = tempfile::tempdir().unwrap();
    fs::set_permissions(temp.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let ws = Workspace::open(temp.path()).unwrap();
    let a = ws.edit_local("a.txt", None, "alpha\nbeta\n").unwrap();
    let b = ws.edit_local("b.txt", None, "one\none\n").unwrap();

    // Second edit fails -> first file must remain untouched
    let fail = ws.apply_batch_edits_local(&[
        BatchEditSpec {
            path: "a.txt".into(),
            expected_revision: Some(a.revision.clone()),
            old_text: "alpha".into(),
            new_text: "ALPHA".into(),
            expected_replacements: None,
        },
        BatchEditSpec {
            path: "b.txt".into(),
            expected_revision: Some(b.revision.clone()),
            old_text: "missing".into(),
            new_text: "TWO".into(),
            expected_replacements: None,
        },
    ]);
    assert!(matches!(fail, Err(Error::Conflict)));
    assert_eq!(ws.read("a.txt").unwrap().content, "alpha\nbeta\n");

    // Multiple sequential edits on a.txt + multi-replacement on b.txt succeed together (including optional revision)
    let receipt = ws
        .apply_batch_edits_local(&[
            BatchEditSpec {
                path: "a.txt".into(),
                expected_revision: Some(a.revision.clone()),
                old_text: "alpha".into(),
                new_text: "ALPHA".into(),
                expected_replacements: None,
            },
            BatchEditSpec {
                path: "a.txt".into(),
                expected_revision: None,
                old_text: "beta".into(),
                new_text: "BETA".into(),
                expected_replacements: None,
            },
            BatchEditSpec {
                path: "b.txt".into(),
                expected_revision: Some(b.revision.clone()),
                old_text: "one".into(),
                new_text: "two".into(),
                expected_replacements: Some(2),
            },
        ])
        .unwrap();
    assert_eq!(receipt.count, 3);
    assert_eq!(receipt.edits.len(), 2);
    assert!(receipt.edits[0].snippet.as_deref().unwrap_or("").contains("ALPHA"));
    assert_eq!(ws.read("a.txt").unwrap().content, "ALPHA\nBETA\n");
    assert_eq!(ws.read("b.txt").unwrap().content, "two\ntwo\n");

    // EditFile without expected_revision succeeds and returns snippet; mismatch produces char-level diff
    let no_rev = Mutation::EditFile {
        path: "a.txt".into(),
        expected_revision: None,
        old_text: "BETA".into(),
        new_text: "GAMMA".into(),
        expected_replacements: None,
    }
    .apply_local(&ws)
    .unwrap();
    assert!(no_rev.snippet.as_deref().unwrap_or("").contains("GAMMA"));
    assert_eq!(ws.read("a.txt").unwrap().content, "ALPHA\nGAMMA\n");

    let mismatch = Mutation::EditFile {
        path: "a.txt".into(),
        expected_revision: None,
        old_text: "ALPHX".into(),
        new_text: "OMEGA".into(),
        expected_replacements: None,
    };
    assert!(matches!(mismatch.apply_local(&ws), Err(Error::Conflict)));
    let diag = mismatch.diagnose_conflict(&ws).unwrap_or_default();
    assert!(diag.contains("{-A-}{+X+}"), "unexpected diag: {diag}");
}
