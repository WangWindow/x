//! Exercise the installed command's argument handling, streams and file output.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

fn run(root: &Path, args: &[&str], input: &[u8]) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_x"))
        .args(args)
        .current_dir(root)
        .env("XDG_CONFIG_HOME", root.join("config"))
        .env("HOME", root)
        // A leftover setting from older versions must not create a log.
        .env("X_LOG_LEVEL", "debug")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    child.wait_with_output().unwrap()
}

fn with_password(root: &Path, args: &[&str]) -> String {
    let result = run(root, args, b"test-password\r\n");
    assert!(result.status.success(), "{args:?} failed: {result:?}");
    let stdout = String::from_utf8(result.stdout).unwrap();
    assert!(!stdout.contains("test-password"));
    assert!(!String::from_utf8_lossy(&result.stderr).contains("test-password"));
    stdout
}

fn test_dir() -> PathBuf {
    let id = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("x-cli-{}-{id}", std::process::id()));
    fs::create_dir(&root).unwrap();
    root
}

#[test]
fn packing_the_current_folder_keeps_the_existing_archive() {
    let root = test_dir();
    let source = root.join("notes");
    fs::create_dir(&source).unwrap();
    fs::write(source.join("todo.txt"), b"test").unwrap();
    fs::write(root.join("notes.zip"), b"keep").unwrap();
    let pack = run(&source, &["pack", ".", "--test"], b"");
    assert!(pack.status.success(), "{pack:?}");
    assert_eq!(fs::read(root.join("notes.zip")).unwrap(), b"keep");
    let extract = run(&root, &["notes_1.zip", "-o", "out"], b"");
    assert!(extract.status.success(), "{extract:?}");
    assert_eq!(fs::read(root.join("out/notes/todo.txt")).unwrap(), b"test");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn unpack_and_bare_paths_share_smart_layout_and_rename_policy() {
    let root = test_dir();
    fs::write(root.join("a b.txt"), b"one").unwrap();
    fs::write(root.join("c.txt"), b"two").unwrap();
    let packed = run(
        &root,
        &["pack", "a b.txt", "c.txt", "-o", "notes.zip", "-t"],
        b"",
    );
    assert!(packed.status.success(), "{packed:?}");
    let listing = run(&root, &["ls", "-1", "notes.zip"], b"");
    assert!(listing.status.success(), "{listing:?}");
    assert_eq!(listing.stdout, b"a b.txt\nc.txt\n");
    assert!(listing.stderr.is_empty());

    for (dir, args) in [
        ("explicit", &["unpack", "../notes.zip"][..]),
        ("shortcut", &["../notes.zip"][..]),
    ] {
        let cwd = root.join(dir);
        fs::create_dir_all(cwd.join("notes")).unwrap();
        fs::write(cwd.join("notes/c.txt"), b"keep").unwrap();
        let result = run(&cwd, args, b"");
        assert!(result.status.success(), "{result:?}");
        assert_eq!(fs::read(cwd.join("notes/c.txt")).unwrap(), b"keep");
        assert_eq!(fs::read(cwd.join("notes_1/a b.txt")).unwrap(), b"one");
        assert_eq!(fs::read(cwd.join("notes_1/c.txt")).unwrap(), b"two");
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn encrypted_volumes_round_trip_through_the_cli() {
    let root = test_dir();
    let data: Vec<_> = (0..1024_u32).flat_map(u32::to_le_bytes).collect();
    fs::write(root.join("sample.bin"), &data).unwrap();

    for name in ["sample.zip", "sample.7z"] {
        let mut args = vec![
            "pack",
            "sample.bin",
            "-o",
            name,
            "--test",
            "--volume-size",
            "256",
            "--password-stdin",
        ];
        if name.ends_with(".7z") {
            args.push("--encrypt-headers");
        }
        assert!(!run(&root, &args, b"\n").status.success());
        assert!(with_password(&root, &args).contains(&format!("{name}.001")));
        assert!(!root.join(name).exists());
        let part = format!("{name}.002");
        assert!(root.join(&part).exists());
        let entries = with_password(&root, &["list", &part, "--password-stdin"]);
        assert!(entries.contains("sample.bin"));
        let test = ["test", &part, "--password-stdin"];
        assert!(!run(&root, &test, b"wrong\n").status.success());
        with_password(&root, &test);
        let out = format!("{name}-out");
        with_password(&root, &["unpack", &part, "-o", &out, "--password-stdin"]);
        assert_eq!(fs::read(root.join(out).join("sample.bin")).unwrap(), data);

        fs::remove_file(root.join(part)).unwrap();
        let first = format!("{name}.001");
        let list = run(
            &root,
            &["list", &first, "--password-stdin"],
            b"test-password\n",
        );
        assert!(!list.status.success());
    }
    assert!(!root.join("config").exists());
    assert!(!root.join(".config").exists());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn list_supports_tree_long_and_script_views() {
    let root = test_dir();
    fs::create_dir_all(root.join("docs/空文件夹")).unwrap();
    fs::write(root.join("docs/note.txt"), b"sample").unwrap();
    let pack = run(&root, &["pack", "docs"], b"");
    assert!(pack.status.success(), "{pack:?}");
    assert!(pack.stderr.is_empty());
    for (flags, expected) in [
        (&["list", "docs.zip"][..], "├── 空文件夹/"),
        (&["ls", "-l", "docs.zip"][..], "MODIFIED (UTC)"),
        (
            &["list", "--tsv", "docs.zip"][..],
            "TYPE\tSIZE\tPACKED\tMODIFIED (UTC)\tNAME",
        ),
    ] {
        let result = run(&root, flags, b"");
        assert!(result.status.success(), "{result:?}");
        let text = String::from_utf8(result.stdout).unwrap();
        assert!(text.contains(expected), "{text}");
        assert!(text.contains("note.txt"));
        assert!(!text.contains('\x1b'));
    }
    let bad = run(&root, &["list", "docs.zip", "-1", "-l"], b"");
    assert_eq!(bad.status.code(), Some(2));
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn progress_uses_stderr_and_waits_for_publication() {
    let root = test_dir();
    fs::write(root.join("first"), b"abc").unwrap();
    fs::write(root.join("second"), b"defgh").unwrap();
    let pack = [
        "pack",
        "first",
        "second",
        "-o",
        "a.zip",
        "-s",
        "256",
        "-t",
        "--progress",
        "always",
    ];
    let unpack = ["unpack", "a.zip.001", "-o", "out", "--progress", "always"];
    for args in [&pack[..], &unpack[..]] {
        let output = run(&root, args, b"");
        assert!(output.status.success(), "{output:?}");
        assert!(!output.stdout.contains(&b'%'));
        let text = String::from_utf8(output.stderr).unwrap();
        assert!(!text.contains(['\r', '\x1b']));
        assert!(text.contains("0%  0 B / 8 B"), "{text}");
        assert_eq!(text.matches("100%").count(), 1);
        assert!(text.contains("100%  8 B"), "{text}");
    }
    let conflict = run(&root, &pack, b"");
    assert!(!conflict.status.success());
    assert!(!String::from_utf8_lossy(&conflict.stderr).contains("100%"));
    let silent = run(
        &root,
        &["a.zip.001", "--progress", "never", "-o", "silent"],
        b"",
    );
    assert!(silent.status.success(), "{silent:?}");
    assert!(silent.stderr.is_empty());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn batch_unpacks_to_distinct_folders_and_shares_one_stdin_password() {
    let root = test_dir();
    fs::create_dir_all(root.join("out/docs")).unwrap();
    fs::write(root.join("out/docs/file"), b"keep").unwrap();
    for (name, contents) in [("docs.zip", "first"), ("docs.7z", "second")] {
        fs::write(root.join("file"), contents).unwrap();
        with_password(
            &root,
            &["pack", "file", "-o", name, "-j2", "-t", "--password-stdin"],
        );
    }
    let verified = with_password(
        &root,
        &[
            "test",
            "docs.zip",
            "docs.7z",
            "--password-stdin",
            "--threads",
            "auto",
        ],
    );
    assert_eq!(verified.lines().count(), 2);
    let result = run(
        &root,
        &[
            "unpack",
            "docs.zip",
            "docs.7z",
            "-o",
            "out",
            "--password-stdin",
            "-j",
            "2",
            "--progress",
            "always",
        ],
        b"test-password\n",
    );
    assert!(result.status.success(), "{result:?}");
    let stdout = String::from_utf8(result.stdout).unwrap();
    assert_eq!(
        stdout.lines().collect::<Vec<_>>(),
        [
            "unpacked: docs.zip -> out/docs_1",
            "unpacked: docs.7z -> out/docs_2"
        ]
    );
    assert!(String::from_utf8_lossy(&result.stderr).contains("100%  2/2 archives"));
    assert_eq!(fs::read(root.join("out/docs/file")).unwrap(), b"keep");
    assert_eq!(fs::read(root.join("out/docs_1/file")).unwrap(), b"first");
    assert_eq!(fs::read(root.join("out/docs_2/file")).unwrap(), b"second");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn batch_coalesces_volumes_and_finishes_valid_archives_after_a_failure() {
    let root = test_dir();
    let bytes: Vec<_> = (0..1024_u32).flat_map(u32::to_le_bytes).collect();
    fs::write(root.join("file"), &bytes).unwrap();
    let pack = run(
        &root,
        &["pack", "file", "-o", "data.zip", "-s", "256", "-j1"],
        b"",
    );
    assert!(pack.status.success(), "{pack:?}");
    let result = run(
        &root,
        &[
            "unpack",
            "missing.zip",
            "data.zip.002",
            "data.zip.001",
            "-o",
            "out",
            "--progress",
            "always",
            "--threads",
            "1",
        ],
        b"",
    );
    assert_eq!(result.status.code(), Some(1));
    let stderr = String::from_utf8(result.stderr).unwrap();
    assert!(
        stderr.contains("missing.zip") && stderr.contains("1 of 2 archives failed"),
        "{stderr}"
    );
    assert!(!stderr.contains("100%"));
    assert_eq!(fs::read(root.join("out/data/file")).unwrap(), bytes);
    assert_eq!(fs::read_dir(root.join("out")).unwrap().count(), 1);
    let bare = run(&root, &["data.zip.002", "-j1", "-o", "bare"], b"");
    assert!(bare.status.success(), "{bare:?}");
    assert_eq!(fs::read(root.join("bare/file")).unwrap(), bytes);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn batch_smart_layout_groups_loose_files_once_and_avoids_dot_components() {
    let root = test_dir();
    fs::write(root.join("one"), b"1").unwrap();
    fs::write(root.join("two"), b"2").unwrap();
    let pack = run(&root, &["pack", "one", "two", "-o", "notes.zip"], b"");
    assert!(pack.status.success(), "{pack:?}");
    fs::copy(root.join("notes.zip"), root.join("...zip")).unwrap();
    let result = run(
        &root,
        &["unpack", "notes.zip", "...zip", "-o", "out", "--smart"],
        b"",
    );
    assert!(result.status.success(), "{result:?}");
    for folder in ["notes", "archive"] {
        let parent = root.join("out").join(folder);
        assert_eq!(fs::read(parent.join("one")).unwrap(), b"1");
        assert_eq!(fs::read(parent.join("two")).unwrap(), b"2");
    }
    fs::remove_dir_all(root).unwrap();
}
