use std::fs;
use std::path::PathBuf;

use clap::{Parser, error::ErrorKind};

use super::{Cli, Command, pack::default_pack_path, unpack::OverwriteMode};

#[test]
fn parses_list_command_with_a_path() {
    let cli = Cli::try_parse_from(["x", "list", "archive.zip"]).expect("list command should parse");
    assert!(matches!(cli.command, Some(Command::List { .. })));
}

#[test]
fn bare_invocation_has_no_action() {
    let cli = Cli::try_parse_from(["x"]).expect("no arguments should be accepted");
    assert!(cli.command.is_none());
    assert!(cli.archive.is_none());
}

#[test]
fn parses_a_bare_archive_for_extraction() {
    let cli =
        Cli::try_parse_from(["x", "my archive.zip"]).expect("a single path should be accepted");
    assert!(cli.command.is_none());
    assert_eq!(cli.archive, Some(PathBuf::from("my archive.zip")));
    assert_eq!(cli.unpack.output, None);
    assert!(!cli.unpack.here);
    assert!(!cli.unpack.smart);
}

#[test]
fn rejects_extraction_options_on_unrelated_commands() {
    assert!(Cli::try_parse_from(["x", "--smart", "list", "archive.zip"]).is_err());
    assert!(Cli::try_parse_from(["x", "file.zip", "formats"]).is_err());
}

#[test]
fn unpack_requires_an_archive_even_when_only_options_are_present() {
    for args in [
        &["x", "unpack"][..],
        &["x", "-o", "out"],
        &["x", "--here"],
        &["x", "--overwrite", "skip"],
        &["x", "--smart"],
        &["x", "--threads", "2"],
        &["x", "-f", "zip"],
        &["x", "--password-stdin"],
        &["x", "-p", "example"],
    ] {
        let error = Cli::try_parse_from(args).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::MissingRequiredArgument, "{args:?}");
    }
}

#[test]
fn unpack_accepts_read_options_and_rejects_conflicting_destinations() {
    for command in ["unpack", "extract"] {
        let cli = Cli::try_parse_from(["x", command, "notes.zip", "-f", "zip", "--here"]).unwrap();
        let Some(Command::Unpack { archives, options }) = cli.command else {
            panic!("expected unpack");
        };
        assert_eq!(archives, [PathBuf::from("notes.zip")]);
        assert_eq!(options.read.format.as_deref(), Some("zip"));
        assert!(options.here);
        assert_eq!(options.overwrite, OverwriteMode::Rename);
    }
    assert!(Cli::try_parse_from(["x", "unpack", "a.zip", "-o", "out", "--here"]).is_err());
}

#[test]
fn disambiguates_commands_from_archive_names() {
    let cli = Cli::try_parse_from(["x", "formats"]).expect("formats command should parse");
    assert!(matches!(cli.command, Some(Command::Formats)));
    let cli = Cli::try_parse_from(["x", "--", "formats"])
        .expect("an escaped command name should be treated as a path");
    assert!(cli.command.is_none());
    assert_eq!(cli.archive, Some(PathBuf::from("formats")));
}

#[test]
fn parses_multiple_pack_sources() {
    let cli = Cli::try_parse_from(["x", "pack", "one", "two", "-o", "archive.7z"])
        .expect("multiple sources should parse");
    let Some(Command::Pack(args)) = cli.command else {
        panic!("expected pack command");
    };
    assert_eq!(args.sources.len(), 2);
    assert_eq!(args.output, Some(PathBuf::from("archive.7z")));
}

#[test]
fn parses_extract_output_and_overwrite_options() {
    let cli = Cli::try_parse_from([
        "x",
        "archive.zip",
        "--output",
        "out",
        "--overwrite",
        "replace",
        "--smart",
        "--password",
        "secret",
    ])
    .expect("extract options should parse");
    assert!(cli.command.is_none());
    assert_eq!(cli.archive, Some(PathBuf::from("archive.zip")));
    assert_eq!(cli.unpack.output, Some(PathBuf::from("out")));
    assert!(!cli.unpack.here);
    assert_eq!(cli.unpack.overwrite, OverwriteMode::Replace);
    assert!(cli.unpack.smart);
    assert!(!format!("{cli:?}").contains("secret"));
    let password = cli
        .unpack
        .read
        .password
        .for_creation(false)
        .unwrap()
        .unwrap();
    assert_eq!(password.as_bytes(), b"secret");
}

#[test]
fn parses_rename_overwrite_mode() {
    let cli = Cli::try_parse_from(["x", "archive.zip", "--overwrite", "rename"])
        .expect("rename overwrite should parse");
    assert_eq!(cli.unpack.overwrite, OverwriteMode::Rename);
}

#[test]
fn parses_extract_here() {
    let cli = Cli::try_parse_from(["x", "archive.zip", "--here", "--smart"])
        .expect("extract --here should parse");
    assert!(cli.unpack.here);
    assert!(cli.unpack.smart);
    assert_eq!(cli.archive, Some(PathBuf::from("archive.zip")));
}

#[test]
fn parses_pack_options() {
    let cli = Cli::try_parse_from([
        "x", "pack", "notes", "photos", "-o", "out.7z", "--format", "7z", "-l", "9", "-p",
        "secret", "--solid", "--test",
    ])
    .expect("pack options should parse");
    let Some(Command::Pack(args)) = cli.command else {
        panic!("expected pack command");
    };
    assert_eq!(
        args.sources,
        [PathBuf::from("notes"), PathBuf::from("photos")]
    );
    assert_eq!(args.output, Some(PathBuf::from("out.7z")));
    assert_eq!(args.format.as_deref(), Some("7z"));
    assert_eq!(args.level, Some(9));
    let password = args.password.for_creation(false).unwrap().unwrap();
    assert_eq!(password.as_bytes(), b"secret");
    assert!(args.solid);
    assert!(args.test);
}

#[test]
fn pack_keeps_legacy_spellings_for_existing_scripts() {
    for (command, split) in [
        ("pack", "-s"),
        ("c", "--split"),
        ("create", "--volume-size"),
    ] {
        let cli = Cli::try_parse_from(["x", command, "docs", split, "100M", "-t"]).unwrap();
        let Some(Command::Pack(args)) = cli.command else {
            panic!("expected pack");
        };
        assert_eq!(args.volume_size, Some(100 << 20));
        assert!(args.test);
    }
}

#[test]
fn default_pack_path_uses_the_first_source() {
    let root = std::env::temp_dir().join(format!(
        "x-pack-path-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos()
    ));
    fs::create_dir_all(&root).expect("test root");
    let source = root.join("photos");
    fs::create_dir_all(&source).expect("source");
    assert_eq!(
        default_pack_path(std::slice::from_ref(&source), "zip", false).unwrap(),
        root.join("photos.zip")
    );

    fs::write(root.join("photos.zip"), b"existing").expect("existing output");
    assert_eq!(
        default_pack_path(std::slice::from_ref(&source), "zip", false).unwrap(),
        root.join("photos_1.zip")
    );
    fs::write(root.join("photos_1.zip.001"), b"existing part").unwrap();
    assert_eq!(
        default_pack_path(&[source], "zip", true).unwrap(),
        root.join("photos_2.zip")
    );
    fs::remove_dir_all(root).expect("cleanup");
}

#[test]
fn bounds_creation_compression_level() {
    assert!(Cli::try_parse_from(["x", "pack", "docs", "-l", "9"]).is_ok());
    assert!(Cli::try_parse_from(["x", "pack", "docs", "-l", "10"]).is_err());
}

#[test]
fn pack_accepts_positive_volume_sizes_and_rejects_overflow() {
    use super::pack::parse_volume_size;
    assert_eq!(parse_volume_size("128").unwrap(), 128);
    assert_eq!(parse_volume_size("64KiB").unwrap(), 64 * 1024);
    assert_eq!(parse_volume_size("100M").unwrap(), 100 << 20);
    assert_eq!(parse_volume_size("2g").unwrap(), 2 << 30);
    for bad in ["0", "-1", "G", "1.5M", "18446744073709551615G"] {
        assert!(parse_volume_size(bad).is_err(), "{bad}");
    }
}

#[test]
fn password_input_methods_are_exclusive() {
    for args in [
        vec!["x", "pack", "docs", "--encrypt", "--password-stdin"],
        vec!["x", "list", "a.7z", "--password-stdin", "-p", "example"],
        vec!["x", "a.zip", "--password-stdin", "-p", "example"],
    ] {
        assert!(Cli::try_parse_from(args).is_err());
    }
}

#[test]
fn thread_selection_is_scoped_to_codec_operations() {
    for args in [
        &["pack", "file", "--threads", "auto"][..],
        &["test", "a.zip", "b.7z", "-j", "1"],
        &["unpack", "-j4", "a.zip", "b.7z"],
        &["a.zip", "--threads=256"],
    ] {
        assert!(Cli::try_parse_from(["x"].into_iter().chain(args.iter().copied())).is_ok());
    }
    for value in ["0", "-1", "257", "many"] {
        assert!(Cli::try_parse_from(["x", "pack", "docs", "--threads", value]).is_err());
    }
    assert!(Cli::try_parse_from(["x", "list", "docs.zip", "-j", "2"]).is_err());
}
