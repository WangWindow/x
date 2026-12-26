//! Inspect and verify archives.

use super::{
    batch, engine,
    password::{PasswordArgs, PasswordSource},
    require_format,
    threads::Threads,
};
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use x_archive::{ArchiveEngine, ArchiveError, ArchiveFormatId, ArchiveOptions, ArchiveResult};

pub(super) fn print_formats(engine: &ArchiveEngine) -> ArchiveResult<()> {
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

#[derive(Debug, clap::Args)]
pub(super) struct ReadOptions {
    /// Override format detection.
    #[arg(short, long)]
    pub(super) format: Option<String>,
    #[command(flatten)]
    pub(super) password: PasswordArgs,
}

pub(super) struct ReadSettings {
    pub(super) options: ArchiveOptions,
    prompt: bool,
}

impl ReadOptions {
    pub(super) fn resolve(self, threads: Threads) -> ArchiveResult<ReadSettings> {
        let format = self
            .format
            .as_deref()
            .map(|value| require_format(&engine()?, value))
            .transpose()?;
        let mut options = threads.into_options().with_format(format);
        let password = self.password.supplied()?;
        let prompt = password.is_none() && std::io::stdin().is_terminal();
        if let Some(password) = password {
            options = options.with_password(password);
        }
        Ok(ReadSettings { options, prompt })
    }
}

impl ReadSettings {
    pub(super) fn for_archive(&self, path: &Path) -> ArchiveOptions {
        let options = self.options.clone();
        if self.prompt {
            options.with_password_provider(Arc::new(PasswordSource::new(path)))
        } else {
            options
        }
    }
}

pub(super) fn detect_archive(path: &Path) -> ArchiveResult<()> {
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

pub(super) fn test_archives(
    archives: Vec<PathBuf>,
    args: ReadOptions,
    threads: Threads,
) -> ArchiveResult<()> {
    let settings = args.resolve(threads)?;
    batch::run(
        batch::unique(archives),
        settings,
        false,
        |_| Ok(()),
        |path, (), options| {
            let report = x_archive::test_archive_path(path.to_owned(), &options)?;
            Ok(format!(
                "verified: {} ({}, {} entries)",
                path.display(),
                report
                    .format
                    .unwrap_or_else(|| ArchiveFormatId::new("unknown")),
                report.entries_completed
            ))
        },
    )
}
