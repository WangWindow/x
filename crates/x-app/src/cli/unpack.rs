//! Destination selection and conflict handling for both unpack syntaxes.

use super::{batch, progress::Progress, read::ReadOptions, threads::Threads};
use clap::{Args, ValueEnum};
use std::fs;
use std::path::{Path, PathBuf};
use x_archive::{ArchiveError, ArchiveResult, OverwritePolicy};

#[derive(Debug, Args)]
pub(super) struct UnpackOptions {
    /// Extract into DIR. Multiple archives get separate folders.
    #[arg(short, long, value_name = "DIR", conflicts_with = "here")]
    pub(super) output: Option<PathBuf>,
    /// Extract beside the archive.
    #[arg(long)]
    pub(super) here: bool,
    /// Group multiple top-level items under the archive name.
    #[arg(long)]
    pub(super) smart: bool,
    /// Resolve name conflicts.
    #[arg(long, value_enum, value_name = "MODE", default_value = "rename")]
    pub(super) overwrite: OverwriteMode,
    #[command(flatten)]
    pub(super) read: ReadOptions,
    #[command(flatten)]
    progress: Progress,
    #[command(flatten)]
    threads: Threads,
}

/// How extraction handles an existing destination.
#[derive(Clone, Copy, Debug, Eq, PartialEq, ValueEnum)]
pub(super) enum OverwriteMode {
    Error,
    Replace,
    Skip,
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

pub(super) fn unpack_archives(archives: Vec<PathBuf>, args: UnpackOptions) -> ArchiveResult<()> {
    let archives = batch::unique(archives);
    let multiple = archives.len() > 1;
    let settings = args.read.resolve(args.threads)?;
    // A batch already groups loose files under the archive name.
    let smart = !multiple && (args.smart || (!args.here && args.output.is_none()));
    let overwrite = args.overwrite.into();
    let prepare = |archive: &Path| {
        let base = if args.here {
            archive.parent().filter(|p| !p.as_os_str().is_empty())
        } else {
            args.output.as_deref()
        }
        .unwrap_or(Path::new("."));
        if multiple {
            reserve_folder(base, archive)
        } else {
            Ok(base.to_owned())
        }
    };
    let progress = args.progress.enabled();
    batch::run(
        archives,
        settings,
        progress,
        prepare,
        |archive, destination, options| {
            let result = if progress && !multiple {
                let loaded = x_archive::load_archive(archive.to_owned(), &options)?;
                args.progress
                    .run("Unpacking", loaded.unpacked_size(), options, |options| {
                        loaded.extract_to(&destination, smart, overwrite, options)
                    })
            } else {
                x_archive::extract_with_options(archive, &destination, smart, overwrite, &options)
            };
            if multiple && result.is_err() {
                // Only remove an empty folder reserved by this command.
                let _ = fs::remove_dir(&destination);
            }
            let root = result?;
            Ok(format!(
                "unpacked: {} -> {}",
                archive.display(),
                root.display()
            ))
        },
    )
}

fn reserve_folder(base: &Path, archive: &Path) -> ArchiveResult<PathBuf> {
    fs::create_dir_all(base)?;
    let stem = x_archive::archive_stem(archive);
    for index in 0..10_000 {
        let path = if index == 0 {
            base.join(&stem)
        } else {
            base.join(format!("{stem}_{index}"))
        };
        match fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error.into()),
        }
    }
    Err(ArchiveError::invalid_input(
        "no free folder name for archive",
    ))
}
