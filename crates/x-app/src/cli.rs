//! Command-line arguments and dispatch.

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

mod batch;
mod list;
mod pack;
mod password;
mod progress;
mod read;
#[cfg(test)]
mod tests;
mod threads;
mod unpack;

use clap::{ArgGroup, CommandFactory, Parser, Subcommand};
use std::path::PathBuf;
use x_archive::{ArchiveEngine, ArchiveError, ArchiveFormatId, ArchiveResult};

use pack::PackArgs;
use read::ReadOptions;
use unpack::UnpackOptions;

const HELP: &str = "{about}

{usage-heading} {usage}

Commands:
{subcommands}

Examples:
  x pack notes photos -o backup.zip
  x unpack backup.zip -o restored
  x list backup.zip
  x ls -l backup.zip

x ARCHIVE is short for x unpack ARCHIVE.
Run x <COMMAND> --help for options, or x --version for the version.";

/// Command-line arguments for the x archive utility.
#[derive(Debug, Parser)]
#[command(
    name = "x",
    bin_name = "x",
    version,
    about = "Pack, unpack and inspect archives",
    help_template = HELP,
    override_usage = "x <COMMAND> [OPTIONS]\n       x <ARCHIVE> [OPTIONS]",
    args_conflicts_with_subcommands = true,
    group(ArgGroup::new("unpack-options")
        .args(["output", "here", "smart", "overwrite", "format", "password", "password_stdin", "progress", "threads"])
        .multiple(true)
        .requires("archive"))
)]
pub struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
    #[arg(value_name = "ARCHIVE")]
    archive: Option<PathBuf>,
    #[command(flatten)]
    unpack: UnpackOptions,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Create an archive from files or folders.
    #[command(
        alias = "create",
        alias = "c",
        after_help = "Examples:\n  x pack notes\n  x pack notes photos -o backup.7z -s 100M --test"
    )]
    Pack(PackArgs),
    /// Extract one or more archives. Multiple archives get separate folders.
    #[command(
        alias = "extract",
        after_help = "Examples:\n  x unpack backup.zip\n  x unpack backup.zip -o restored\n  x unpack photos.zip docs.7z -o out -j 4"
    )]
    Unpack {
        /// Archives or numbered volumes to extract.
        #[arg(required = true, value_name = "ARCHIVE")]
        archives: Vec<PathBuf>,
        #[command(flatten)]
        options: UnpackOptions,
    },
    /// Show the archive as a directory tree.
    #[command(visible_alias = "ls")]
    List {
        /// Archive to inspect.
        archive: PathBuf,
        #[command(flatten)]
        style: list::ListStyle,
        #[command(flatten)]
        options: ReadOptions,
    },
    /// Verify archive integrity.
    Test {
        #[command(flatten)]
        threads: threads::Threads,
        /// Archives to verify.
        #[arg(required = true, value_name = "ARCHIVE")]
        archives: Vec<PathBuf>,
        #[command(flatten)]
        options: ReadOptions,
    },
    /// Identify the archive format.
    Detect {
        /// File to identify.
        archive: PathBuf,
    },
    /// Show supported formats and methods.
    Formats,
}

/// Runs an archive command. A bare archive path uses the same options as `unpack`.
pub fn run(cli: Cli) -> ArchiveResult<()> {
    let command = match (cli.command, cli.archive) {
        (Some(command), _) => command,
        (None, Some(archive)) => Command::Unpack {
            archives: vec![archive],
            options: cli.unpack,
        },
        (None, None) => {
            out!("{}", Cli::command().render_help());
            return Ok(());
        }
    };

    match command {
        Command::Pack(args) => pack::pack_archive(&engine()?, args),
        Command::Unpack { archives, options } => unpack::unpack_archives(archives, options),
        Command::List {
            archive,
            options,
            style,
        } => list::list_archive(&archive, options, style),
        Command::Test {
            archives,
            options,
            threads,
        } => read::test_archives(archives, options, threads),
        Command::Detect { archive } => read::detect_archive(&archive),
        Command::Formats => read::print_formats(&engine()?),
    }
}

fn engine() -> ArchiveResult<ArchiveEngine> {
    ArchiveEngine::load().map_err(|error| ArchiveError::backend("Format7zF", error.to_string()))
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
