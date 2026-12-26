//! Inspect and verify archives.

use super::{engine, password::PasswordArgs, require_format};
use crate::display::{format_bytes, format_timestamp};
use std::path::Path;
use std::sync::Arc;
use x_archive::{
    ArchiveEngine, ArchiveEntry, ArchiveError, ArchiveFormatId, ArchiveOptions, ArchiveResult,
};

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

impl ReadOptions {
    pub(super) fn into_options(self) -> ArchiveResult<ArchiveOptions> {
        let format = self
            .format
            .as_deref()
            .map(|value| require_format(&engine()?, value))
            .transpose()?;
        Ok(ArchiveOptions::default()
            .with_format(format)
            .with_password_provider(Arc::new(self.password.for_reading()?)))
    }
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

pub(super) fn list_archive(path: &Path, args: ReadOptions, names_only: bool) -> ArchiveResult<()> {
    let archive = x_archive::load_archive(path.to_owned(), &args.into_options()?)?;
    if names_only {
        for entry in &archive.entries {
            out!("{}", entry.name);
        }
        return Ok(());
    }
    out!("TYPE\tSIZE\tPACKED\tMODIFIED (UTC)\tNAME");
    for entry in &archive.entries {
        print_entry(entry);
    }
    err!("{} entries", archive.entries.len());
    Ok(())
}

pub(super) fn test_archive(path: &Path, args: ReadOptions) -> ArchiveResult<()> {
    let report = x_archive::test_archive_path(path.to_owned(), &args.into_options()?)?;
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
