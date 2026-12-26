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
