#![forbid(unsafe_code)]
#![doc = "x archive manager: command-line tools and desktop interface."]

mod display;
mod integration;
pub mod logging;
mod output;
mod settings;
pub mod ui;

macro_rules! out {
    ($($arg:tt)*) => {
        $crate::output::line(format_args!($($arg)*))
    };
}

macro_rules! err {
    ($($arg:tt)*) => {
        $crate::output::error(format_args!($($arg)*))
    };
}

use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use clap::error::ErrorKind;
use clap::{CommandFactory, Parser, Subcommand, ValueEnum};
use x_archive::{
    ArchiveEngine, ArchiveEntry, ArchiveError, ArchiveFormatId, ArchiveResult, CreateOptions,
    FormatCapability, OverwritePolicy, Password, PasswordProvider, PasswordReason, PasswordRequest,
};

use crate::display::{format_bytes, format_timestamp};

/// x archive command-line interface.
#[derive(Debug, Parser)]
#[command(
    name = "x",
    bin_name = "x",
    version,
    about = "Extract, pack, and inspect archives with Format7zF",
    long_about = "Without arguments, x opens the desktop interface. Give it an archive to extract \
                  with smart layout:\n\n  x backup.zip\n  x backup.zip -o folder\n\nPack files with \
                  the output extension choosing the format:\n\n  x pack notes photos -o backup.zip\n\n\
                  Use `x --mode gui ARCHIVE` to open an archive in the desktop interface. Use \
                  `x -- ARCHIVE` if the path starts with a dash or matches a command name.",
    override_usage = "x [OPTIONS] [ARCHIVE]\n       x <COMMAND>"
)]
pub struct Cli {
    /// Explicitly choose the desktop interface or the terminal.
    #[arg(short = 'm', long, value_enum, value_name = "MODE")]
    mode: Option<Mode>,
    /// Extract into this folder instead of the current folder.
    #[arg(short = 'o', long, value_name = "DIR", conflicts_with = "here")]
    output: Option<PathBuf>,
    /// Extract into the archive's own folder.
    #[arg(long)]
    here: bool,
    /// Choose a safe subfolder instead of extracting directly into the destination.
    #[arg(long)]
    smart: bool,
    /// How extraction handles existing paths (default: rename).
    #[arg(long, value_enum, value_name = "MODE")]
    overwrite: Option<OverwriteMode>,
    /// Force a Format7zF handler for extraction.
    #[arg(long, value_name = "FORMAT")]
    format: Option<String>,
    /// Archive password. Without it, x prompts when the terminal is interactive.
    #[arg(short = 'p', long, value_name = "PASSWORD")]
    password: Option<String>,
    /// Archive to extract.
    #[arg(value_name = "ARCHIVE")]
    archive: Option<PathBuf>,
    #[command(subcommand)]
    command: Option<Command>,
}

impl Cli {
    /// Parses the startup arguments, reporting invalid combinations in the terminal.
    pub fn parse_invocation() -> Self {
        let cli = Self::parse();
        let extraction_options = cli.output.is_some()
            || cli.here
            || cli.smart
            || cli.overwrite.is_some()
            || cli.format.is_some()
            || cli.password.is_some();
        if cli.command.is_some() {
            if cli.archive.is_some() {
                Self::command()
                    .error(
                        ErrorKind::ArgumentConflict,
                        "an archive path cannot be combined with a command",
                    )
                    .exit();
            }
            if cli.mode == Some(Mode::Gui) {
                Self::command()
                    .error(ErrorKind::ArgumentConflict, "GUI mode cannot run a command")
                    .exit();
            }
            if extraction_options {
                Self::command()
                    .error(
                        ErrorKind::ArgumentConflict,
                        "extraction options cannot be combined with a command",
                    )
                    .exit();
            }
        }
        if cli.mode == Some(Mode::Gui) && extraction_options {
            Self::command()
                .error(
                    ErrorKind::ArgumentConflict,
                    "extraction options cannot be combined with GUI mode",
                )
                .exit();
        }
        cli
    }
}

/// Whether x runs in the terminal or opens the desktop interface.
#[derive(Clone, Copy, Debug, Eq, PartialEq, ValueEnum)]
enum Mode {
    /// Extract, pack, and inspect from the terminal.
    Cli,
    /// Open the desktop interface.
    Gui,
}

/// A command exposed by the `x` executable.
#[derive(Debug, Subcommand)]
enum Command {
    /// Show handlers and compression methods exposed by Format7zF.
    Formats,
    /// Show the diagnostic log path, or open its folder.
    Log {
        /// Open the log file's folder.
        #[arg(long)]
        open: bool,
    },
    /// Detect an archive format from its contents and filename hint.
    Detect {
        /// Archive file to inspect.
        input: PathBuf,
    },
    /// List archive entries and metadata.
    #[command(alias = "ls")]
    List {
        /// Archive file to list.
        archive: PathBuf,
        /// Force a Format7zF handler instead of detecting one.
        #[arg(long, value_name = "FORMAT")]
        format: Option<String>,
        /// Password for an encrypted archive.
        #[arg(short = 'p', long, value_name = "PASSWORD")]
        password: Option<String>,
    },
    /// Verify archive structure and file data.
    Test {
        /// Archive file to verify.
        archive: PathBuf,
        /// Force a Format7zF handler instead of detecting one.
        #[arg(long, value_name = "FORMAT")]
        format: Option<String>,
        /// Password for an encrypted archive.
        #[arg(short = 'p', long, value_name = "PASSWORD")]
        password: Option<String>,
    },
    /// Create an archive from files or folders.
    #[command(alias = "create", alias = "c")]
    Pack {
        /// Files or folders to include.
        #[arg(required = true, num_args = 1.., value_name = "PATH")]
        sources: Vec<PathBuf>,
        /// Output archive. Defaults to the first source name beside it.
        #[arg(short = 'o', long = "output", value_name = "FILE")]
        output: Option<PathBuf>,
        /// Archive format. The output extension chooses it when omitted.
        #[arg(short = 'f', long = "format", value_name = "FORMAT")]
        format: Option<String>,
        /// Compression level from 0 (store) to 9 (maximum).
        #[arg(short = 'l', long, value_name = "0-9", value_parser = parse_compression_level)]
        level: Option<u32>,
        /// Provider compression method identifier.
        #[arg(long, value_name = "METHOD")]
        method: Option<String>,
        /// Encrypt the archive with this password.
        #[arg(short = 'p', long, value_name = "PASSWORD")]
        password: Option<String>,
        /// Encrypt archive headers when the format supports it.
        #[arg(long, requires = "password")]
        encrypt_headers: bool,
        /// Use solid compression when the format supports it.
        #[arg(long)]
        solid: bool,
        /// Verify the new archive before reporting success.
        #[arg(long)]
        test: bool,
    },
}

/// How extraction handles an existing destination.
#[derive(Clone, Copy, Debug, Eq, PartialEq, ValueEnum)]
enum OverwriteMode {
    /// Stop when a destination already exists.
    Error,
    /// Replace an existing regular file or link.
    Replace,
    /// Keep the existing destination and skip the archive entry.
    Skip,
    /// Auto-rename conflicting files and top-level folders with a numbered suffix.
    Rename,
}

impl From<OverwriteMode> for OverwritePolicy {
    fn from(mode: OverwriteMode) -> Self {
        match mode {
            OverwriteMode::Error => Self::Error,
            OverwriteMode::Replace => Self::Replace,
            OverwriteMode::Skip => Self::Skip,
            OverwriteMode::Rename => Self::Rename,
        }
    }
}

/// Launches the desktop interface or executes a terminal command.
pub fn run(cli: Cli) -> ArchiveResult<()> {
    if cli.mode == Some(Mode::Gui) {
        return ui::run(cli.archive);
    }

    if let Some(command) = cli.command {
        return run_command(command);
    }

    let Some(archive) = cli.archive else {
        if cli.mode == Some(Mode::Cli) {
            return print_help();
        }
        return ui::run(None);
    };

    let explicit_destination = cli.here || cli.output.is_some();
    let destination = if cli.here {
        archive_folder(&archive)
    } else {
        cli.output.unwrap_or_else(|| PathBuf::from("."))
    };
    let smart = cli.smart || !explicit_destination;
    extract_archive(
        &engine()?,
        &archive,
        &destination,
        cli.format.as_deref(),
        cli.overwrite.unwrap_or(OverwriteMode::Rename).into(),
        smart,
        password_source(cli.password),
    )
}

fn run_command(command: Command) -> ArchiveResult<()> {
    match command {
        Command::Formats => print_formats(&engine()?),
        Command::Log { open } => show_log(open),
        Command::Detect { input } => detect_archive(&engine()?, &input),
        Command::List {
            archive,
            format,
            password,
        } => list_archive(
            &engine()?,
            &archive,
            format.as_deref(),
            password_source(password),
        ),
        Command::Test {
            archive,
            format,
            password,
        } => test_archive(
            &engine()?,
            &archive,
            format.as_deref(),
            password_source(password),
        ),
        Command::Pack {
            sources,
            output,
            format,
            level,
            method,
            password,
            encrypt_headers,
            solid,
            test,
        } => pack_archive(
            &engine()?,
            &sources,
            output,
            format.as_deref(),
            CreateSettings {
                level,
                method,
                password,
                encrypt_headers,
                solid,
                test,
            },
        ),
    }
}

fn print_help() -> ArchiveResult<()> {
    let mut command = Cli::command();
    command.print_help()?;
    println!();
    Ok(())
}

fn archive_folder(path: &Path) -> PathBuf {
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map_or_else(|| PathBuf::from("."), Path::to_owned)
}

fn password_source(password: Option<String>) -> PasswordSource {
    let prompt = password.is_none() && std::io::stdin().is_terminal();
    PasswordSource::new(password, prompt)
}

fn show_log(open: bool) -> ArchiveResult<()> {
    let Some(path) = logging::path() else {
        return Err(ArchiveError::Internal(
            "the diagnostic log is unavailable".to_owned(),
        ));
    };
    out!("{}", path.display());
    if open {
        integration::open_containing_folder(&path)?;
    }
    Ok(())
}

fn engine() -> ArchiveResult<ArchiveEngine> {
    ArchiveEngine::load().map_err(|error| ArchiveError::backend("Format7zF", error.to_string()))
}

fn print_formats(engine: &ArchiveEngine) -> ArchiveResult<()> {
    logging::info(format_args!(
        "formats: {} handlers, {} methods",
        engine.formats().len(),
        engine.methods().len()
    ));
    out!(
        "Format7zF: embedded static provider ({} formats)",
        engine.formats().len()
    );
    for descriptor in engine.formats() {
        let capabilities = descriptor
            .capabilities
            .iter()
            .map(|capability| format!("{capability:?}"))
            .collect::<Vec<_>>()
            .join(",");
        out!(
            "{}\t{}\t[{}]\t{}",
            descriptor.id,
            descriptor.name,
            descriptor.extensions.join(","),
            capabilities
        );
    }
    out!("methods:");
    for method in engine.methods() {
        out!(
            "{}\tdecode={} encode={}\t{}",
            method.id,
            method.can_decode,
            method.can_encode,
            method.name
        );
    }
    Ok(())
}

fn archive_options(
    engine: &ArchiveEngine,
    format_hint: Option<&str>,
    password: PasswordSource,
) -> ArchiveResult<x_archive::ArchiveOptions> {
    let format = match format_hint {
        Some(value) => Some(require_format(engine, value)?),
        None => None,
    };
    Ok(x_archive::ArchiveOptions::default()
        .with_format(format)
        .with_password_provider(Arc::new(password)))
}

fn print_entry(entry: &ArchiveEntry) {
    out!(
        "{:?}\t{}\t{}\t{}\t{}",
        entry.kind,
        entry.size.map_or_else(|| "-".to_owned(), format_bytes),
        entry
            .packed_size
            .map_or_else(|| "-".to_owned(), format_bytes),
        entry
            .modified
            .map_or_else(|| "-".to_owned(), format_timestamp),
        entry.name
    );
}

fn detect_archive(_engine: &ArchiveEngine, path: &Path) -> ArchiveResult<()> {
    logging::info(format_args!("detect archive {}", path.display()));
    match x_archive::detect_archive(path, &x_archive::ArchiveOptions::default())? {
        x_archive::DetectionResult::Detected(candidate) => {
            out!("{}", candidate.descriptor.id);
            Ok(())
        }
        x_archive::DetectionResult::Ambiguous(candidates) => {
            Err(ArchiveError::invalid_input(format!(
                "archive format is ambiguous: {}",
                candidates
                    .iter()
                    .map(|candidate| candidate.descriptor.id.to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            )))
        }
        x_archive::DetectionResult::Unknown => Err(ArchiveError::UnsupportedFormat(format!(
            "could not detect archive format for {}",
            path.display()
        ))),
    }
}

fn list_archive(
    engine: &ArchiveEngine,
    path: &Path,
    format_hint: Option<&str>,
    password: PasswordSource,
) -> ArchiveResult<()> {
    logging::info(format_args!(
        "list archive {} (format hint {:?})",
        path.display(),
        format_hint
    ));
    let options = archive_options(engine, format_hint, password)?;
    let archive = x_archive::load_archive(path.to_owned(), &options)?;
    logging::info(format_args!(
        "listed archive {}: {} entries",
        path.display(),
        archive.entries.len()
    ));
    out!("TYPE\tSIZE\tPACKED\tMODIFIED (UTC)\tNAME");
    for entry in &archive.entries {
        print_entry(entry);
    }
    err!("{} entries", archive.entries.len());
    Ok(())
}

fn test_archive(
    engine: &ArchiveEngine,
    path: &Path,
    format_hint: Option<&str>,
    password: PasswordSource,
) -> ArchiveResult<()> {
    logging::info(format_args!(
        "test archive {} (format hint {:?})",
        path.display(),
        format_hint
    ));
    let options = archive_options(engine, format_hint, password)?;
    let report = x_archive::test_archive_path(path.to_owned(), &options)?;
    logging::info(format_args!(
        "tested archive {}: {} entries",
        path.display(),
        report.entries_completed
    ));
    out!(
        "verified: {} ({}, {} entries)",
        path.display(),
        report
            .format
            .unwrap_or_else(|| { ArchiveFormatId::new("unknown") }),
        report.entries_completed
    );
    Ok(())
}

fn extract_archive(
    engine: &ArchiveEngine,
    path: &Path,
    destination: &Path,
    format_hint: Option<&str>,
    overwrite: OverwritePolicy,
    smart: bool,
    password: PasswordSource,
) -> ArchiveResult<()> {
    logging::info(format_args!(
        "extract archive {} to {} (smart={smart}, overwrite={overwrite:?}, format hint {:?})",
        path.display(),
        destination.display(),
        format_hint
    ));
    let options = archive_options(engine, format_hint, password)?;
    let layout = if smart || overwrite == OverwritePolicy::Rename {
        let archive = x_archive::load_archive(path.to_owned(), &options)?;
        Some(x_archive::plan_extract_layout(
            &archive,
            &std::collections::BTreeSet::new(),
            destination,
            smart,
            overwrite == OverwritePolicy::Rename,
        )?)
    } else {
        None
    };
    let destination = layout.as_ref().map_or_else(
        || destination.to_owned(),
        |layout| layout.destination.clone(),
    );
    x_archive::extract_archive_path(
        path.to_owned(),
        destination.clone(),
        std::collections::BTreeSet::new(),
        overwrite,
        false,
        &options,
    )?;
    let root = layout
        .as_ref()
        .map_or(destination, |layout| layout.root.clone());
    logging::info(format_args!(
        "extracted archive {} to {}",
        path.display(),
        root.display()
    ));
    out!("extracted: {} -> {}", path.display(), root.display());
    Ok(())
}

struct CreateSettings {
    level: Option<u32>,
    method: Option<String>,
    password: Option<String>,
    encrypt_headers: bool,
    solid: bool,
    test: bool,
}

fn pack_archive(
    engine: &ArchiveEngine,
    sources: &[PathBuf],
    output: Option<PathBuf>,
    format_hint: Option<&str>,
    settings: CreateSettings,
) -> ArchiveResult<()> {
    let (archive_path, format) = resolve_pack_output(engine, sources, output, format_hint)?;
    logging::info(format_args!(
        "pack archive {} as {} from {} source(s) (test={})",
        archive_path.display(),
        format,
        sources.len(),
        settings.test
    ));
    let create = CreateOptions {
        compression_method: settings.method,
        compression_level: settings.level,
        password: settings.password.clone().map(Password::new),
        solid: settings.solid.then_some(true),
        header_encryption: settings.encrypt_headers,
        volume_size: None,
    };
    let report = x_archive::create_archive(
        sources.to_vec(),
        archive_path.clone(),
        format,
        create,
        settings.test,
        &x_archive::ArchiveOptions::default(),
    )?;
    logging::info(format_args!(
        "packed archive {} ({} bytes)",
        archive_path.display(),
        report.bytes_written
    ));
    out!(
        "packed: {} ({}, {} bytes)",
        archive_path.display(),
        report
            .format
            .unwrap_or_else(|| { ArchiveFormatId::new("unknown") }),
        report.bytes_written
    );
    Ok(())
}

fn resolve_pack_output(
    engine: &ArchiveEngine,
    sources: &[PathBuf],
    output: Option<PathBuf>,
    format_hint: Option<&str>,
) -> ArchiveResult<(PathBuf, ArchiveFormatId)> {
    let explicit = format_hint
        .map(|value| require_creation_format(engine, value))
        .transpose()?;
    if let Some(mut path) = output {
        let format = if let Some(format) = explicit {
            path.set_extension(format_extension(engine, &format)?);
            format
        } else if path.extension().is_some() {
            resolve_output_format(engine, &path, None)?
        } else {
            path.set_extension("zip");
            require_creation_format(engine, "zip")?
        };
        return Ok((path, format));
    }

    let format = explicit.unwrap_or(require_creation_format(engine, "zip")?);
    let extension = format_extension(engine, &format)?;
    Ok((default_pack_path(sources, &extension), format))
}

fn default_pack_path(sources: &[PathBuf], extension: &str) -> PathBuf {
    let first = sources
        .first()
        .map_or_else(|| Path::new("."), PathBuf::as_path);
    let parent = first
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let stem = if first.is_dir() {
        first.file_name()
    } else {
        first.file_stem()
    }
    .and_then(|stem| stem.to_str())
    .filter(|stem| !stem.is_empty())
    .unwrap_or("archive");
    let mut path = parent.join(format!("{stem}.{extension}"));
    if path.exists() || sources.iter().any(|source| source == &path) {
        for index in 1..10_000 {
            let candidate = parent.join(format!("{stem}_{index}.{extension}"));
            if !candidate.exists() && !sources.iter().any(|source| source == &candidate) {
                path = candidate;
                break;
            }
        }
    }
    path
}

fn format_extension(engine: &ArchiveEngine, format: &ArchiveFormatId) -> ArchiveResult<String> {
    engine
        .formats()
        .iter()
        .find(|descriptor| &descriptor.id == format)
        .and_then(|descriptor| descriptor.extensions.first())
        .cloned()
        .ok_or_else(|| {
            ArchiveError::UnsupportedFormat(format!("no filename extension for format {format}"))
        })
}

fn require_creation_format(engine: &ArchiveEngine, value: &str) -> ArchiveResult<ArchiveFormatId> {
    let format = require_format(engine, value)?;
    if engine
        .formats()
        .iter()
        .any(|descriptor| descriptor.id == format && descriptor.supports(FormatCapability::Create))
    {
        Ok(format)
    } else {
        Err(ArchiveError::UnsupportedFormat(format!(
            "{value} cannot create archives"
        )))
    }
}

fn resolve_output_format(
    engine: &ArchiveEngine,
    path: &Path,
    explicit: Option<&str>,
) -> ArchiveResult<ArchiveFormatId> {
    if let Some(explicit) = explicit {
        return require_format(engine, explicit);
    }
    let hint = path.to_string_lossy();
    let mut matches = engine
        .formats()
        .iter()
        .filter(|descriptor| {
            descriptor.matches_primary_extension(&hint)
                && descriptor.supports(FormatCapability::Create)
        })
        .collect::<Vec<_>>();
    if matches.is_empty() {
        matches = engine
            .formats()
            .iter()
            .filter(|descriptor| {
                descriptor.matches_extension(&hint) && descriptor.supports(FormatCapability::Create)
            })
            .collect();
    }
    match matches.as_slice() {
        [descriptor] => Ok(descriptor.id.clone()),
        [] => Err(ArchiveError::UnsupportedFormat(format!(
            "no writable Format7zF handler matches {}",
            path.display()
        ))),
        _ => Err(ArchiveError::invalid_input(format!(
            "output format is ambiguous: {}",
            matches
                .iter()
                .map(|descriptor| descriptor.id.to_string())
                .collect::<Vec<_>>()
                .join(", ")
        ))),
    }
}

fn require_format(engine: &ArchiveEngine, value: &str) -> ArchiveResult<ArchiveFormatId> {
    let format = ArchiveFormatId::new(value);
    if engine
        .formats()
        .iter()
        .any(|descriptor| descriptor.id == format)
    {
        Ok(format)
    } else {
        Err(ArchiveError::UnsupportedFormat(value.to_owned()))
    }
}

fn parse_compression_level(value: &str) -> Result<u32, String> {
    let level = value
        .parse::<u32>()
        .map_err(|_| format!("compression level must be an integer from 0 to 9, got {value:?}"))?;
    if level > 9 {
        return Err(format!(
            "compression level must be an integer from 0 to 9, got {level}"
        ));
    }
    Ok(level)
}

/// A password supplied on the command line, or a terminal prompt when allowed.
#[derive(Debug, Default)]
struct PasswordSource {
    password: Option<Password>,
    prompt: bool,
    cached: Mutex<Option<Password>>,
}

impl PasswordSource {
    fn new(password: Option<String>, prompt: bool) -> Self {
        Self {
            password: password.map(Password::new),
            prompt,
            cached: Mutex::new(None),
        }
    }
}

impl PasswordProvider for PasswordSource {
    fn request(&self, request: PasswordRequest) -> ArchiveResult<Option<Password>> {
        if let Some(password) = &self.password {
            return Ok(Some(password.clone()));
        }
        if !self.prompt {
            return Ok(None);
        }
        let mut cached = self
            .cached
            .lock()
            .map_err(|_| ArchiveError::Internal("password cache is poisoned".to_owned()))?;
        if request.reason == PasswordReason::Retry {
            cached.take();
        } else if let Some(password) = cached.as_ref() {
            return Ok(Some(password.clone()));
        }
        drop(cached);

        let prompt = format!(
            "password ({:?}, attempt {}): ",
            request.reason, request.attempt
        );
        let password = rpassword::prompt_password(prompt)?;
        let password = (!password.is_empty()).then(|| Password::new(password));
        if let Some(password) = password.as_ref() {
            let mut cached = self
                .cached
                .lock()
                .map_err(|_| ArchiveError::Internal("password cache is poisoned".to_owned()))?;
            *cached = Some(password.clone());
        }
        Ok(password)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use clap::Parser;

    use super::{Cli, Command, Mode, OverwriteMode, default_pack_path, parse_compression_level};

    #[test]
    fn parses_list_command_with_a_path() {
        let cli =
            Cli::try_parse_from(["x", "list", "archive.zip"]).expect("list command should parse");
        assert!(matches!(cli.command, Some(Command::List { .. })));
    }

    #[test]
    fn defaults_to_the_desktop_without_an_archive() {
        let cli = Cli::try_parse_from(["x"]).expect("no arguments should be accepted");
        assert!(cli.command.is_none());
        assert!(cli.archive.is_none());
        assert_eq!(cli.mode, None);
    }

    #[test]
    fn parses_a_bare_archive_for_extraction() {
        let cli =
            Cli::try_parse_from(["x", "my archive.zip"]).expect("a single path should be accepted");
        assert!(cli.command.is_none());
        assert_eq!(cli.archive, Some(PathBuf::from("my archive.zip")));
        assert_eq!(cli.output, None);
        assert!(!cli.here);
        assert!(!cli.smart);
    }

    #[test]
    fn parses_gui_mode() {
        let cli = Cli::try_parse_from(["x", "--mode", "gui", "archive.zip"])
            .expect("GUI mode should parse");
        assert_eq!(cli.mode, Some(Mode::Gui));
        assert_eq!(cli.archive, Some(PathBuf::from("archive.zip")));
    }

    #[test]
    fn disambiguates_terminal_commands_from_desktop_archive_names() {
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
        let Some(Command::Pack {
            sources, output, ..
        }) = cli.command
        else {
            panic!("expected pack command");
        };
        assert_eq!(sources.len(), 2);
        assert_eq!(output, Some(PathBuf::from("archive.7z")));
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
        assert_eq!(cli.output, Some(PathBuf::from("out")));
        assert!(!cli.here);
        assert_eq!(cli.overwrite, Some(OverwriteMode::Replace));
        assert!(cli.smart);
        assert_eq!(cli.password.as_deref(), Some("secret"));
    }

    #[test]
    fn parses_rename_overwrite_mode() {
        let cli = Cli::try_parse_from(["x", "archive.zip", "--overwrite", "rename"])
            .expect("rename overwrite should parse");
        assert_eq!(cli.overwrite, Some(OverwriteMode::Rename));
    }

    #[test]
    fn parses_log_command() {
        let cli = Cli::try_parse_from(["x", "log", "--open"]).expect("log command should parse");
        let Some(Command::Log { open }) = cli.command else {
            panic!("expected log command");
        };
        assert!(open);
    }

    #[test]
    fn parses_extract_here() {
        let cli = Cli::try_parse_from(["x", "archive.zip", "--here", "--smart"])
            .expect("extract --here should parse");
        assert!(cli.here);
        assert!(cli.smart);
        assert_eq!(cli.archive, Some(PathBuf::from("archive.zip")));
    }

    #[test]
    fn parses_pack_options() {
        let cli = Cli::try_parse_from([
            "x", "pack", "notes", "photos", "-o", "out.7z", "--format", "7z", "-l", "9", "-p",
            "secret", "--solid", "--test",
        ])
        .expect("pack options should parse");
        let Some(Command::Pack {
            sources,
            output,
            format,
            level,
            password,
            solid,
            test,
            ..
        }) = cli.command
        else {
            panic!("expected pack command");
        };
        assert_eq!(sources, [PathBuf::from("notes"), PathBuf::from("photos")]);
        assert_eq!(output, Some(PathBuf::from("out.7z")));
        assert_eq!(format.as_deref(), Some("7z"));
        assert_eq!(level, Some(9));
        assert_eq!(password.as_deref(), Some("secret"));
        assert!(solid);
        assert!(test);
    }

    #[test]
    fn extract_has_no_explicit_destination_by_default() {
        let cli = Cli::try_parse_from(["x", "archive.zip"])
            .expect("extract should accept only an archive");
        assert_eq!(cli.output, None);
        assert!(!cli.here);
        assert_eq!(cli.archive, Some(PathBuf::from("archive.zip")));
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
            default_pack_path(std::slice::from_ref(&source), "zip"),
            root.join("photos.zip")
        );

        fs::write(root.join("photos.zip"), b"existing").expect("existing output");
        assert_eq!(
            default_pack_path(&[source], "zip"),
            root.join("photos_1.zip")
        );
        fs::remove_dir_all(root).expect("cleanup");
    }

    #[test]
    fn bounds_creation_compression_level() {
        assert_eq!(parse_compression_level("9"), Ok(9));
        assert!(parse_compression_level("10").is_err());
    }
}
