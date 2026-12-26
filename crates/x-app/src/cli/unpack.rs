//! Destination selection and conflict handling for both unpack syntaxes.

use super::{progress::Progress, read::ReadOptions};
use clap::{Args, ValueEnum};
use std::path::{Path, PathBuf};
use x_archive::{ArchiveResult, OverwritePolicy};

#[derive(Debug, Args)]
pub(super) struct UnpackOptions {
    /// Extract directly into DIR.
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

pub(super) fn unpack_archive(archive: &Path, args: UnpackOptions) -> ArchiveResult<()> {
    let smart = args.smart || (!args.here && args.output.is_none());
    let destination = if args.here {
        archive.parent().filter(|p| !p.as_os_str().is_empty())
    } else {
        args.output.as_deref()
    }
    .unwrap_or(Path::new("."));
    let options = args.read.into_options()?;
    let overwrite = args.overwrite.into();
    let root = if args.progress.enabled() {
        let loaded = x_archive::load_archive(archive.to_owned(), &options)?;
        args.progress
            .run("Unpacking", loaded.unpacked_size(), options, |options| {
                loaded.extract_to(destination, smart, overwrite, options)
            })?
    } else {
        x_archive::extract_with_options(archive, destination, smart, overwrite, &options)?
    };
    out!("unpacked: {} -> {}", archive.display(), root.display());
    Ok(())
}
