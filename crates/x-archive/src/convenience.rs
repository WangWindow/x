//! Path-based operations with the same defaults as the command line.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::{
    ArchiveEngine, ArchiveError, ArchiveFormatId, ArchiveOptions, ArchiveResult, CreateOptions,
    EntryKind, FormatCapability, LoadedArchive, OperationReport, OverwritePolicy,
    create_new_archive, extract_archive_path, load_archive, plan_extract_layout,
};

/// Creates and verifies an archive, inferring the format from the output name.
///
/// Links found inside directories are skipped without following them.
/// Check [OperationReport::symlinks_skipped] and [OperationReport::warnings].
///
/// # Errors
///
/// Returns an error for a directly selected symbolic link, existing output,
/// ambiguous format, or failed creation or verification.
/// Use [`crate::create_archive`] for explicit replacement, passwords or compression settings.
pub fn pack(
    sources: impl IntoIterator<Item = impl Into<PathBuf>>,
    output: impl Into<PathBuf>,
) -> ArchiveResult<OperationReport> {
    let output = output.into();
    if output.symlink_metadata().is_ok() {
        return Err(ArchiveError::invalid_input(format!(
            "output already exists: {}",
            output.display()
        )));
    }
    let format = creation_format_for_path(&crate::operations::load_engine()?, &output)?;
    create_new_archive(
        sources.into_iter().map(Into::into).collect(),
        output,
        format,
        CreateOptions::default(),
        true,
        &ArchiveOptions::default(),
    )
}

/// Extracts with smart layout and automatic conflict renaming. Returns the
/// directory containing the extracted files, including any added subfolder.
///
/// # Errors
///
/// Returns an error if the archive cannot be read or the destination cannot be written.
pub fn extract(path: impl AsRef<Path>, destination: impl AsRef<Path>) -> ArchiveResult<PathBuf> {
    extract_with_options(
        path,
        destination,
        true,
        OverwritePolicy::Rename,
        &ArchiveOptions::default(),
    )
}

/// Extracts an entire archive, with optional smart layout, passwords and progress.
///
/// # Errors
///
/// Propagates planning, archive and filesystem errors. Cancellation stops the operation.
pub fn extract_with_options(
    path: impl AsRef<Path>,
    destination: impl AsRef<Path>,
    smart: bool,
    overwrite: OverwritePolicy,
    options: &ArchiveOptions,
) -> ArchiveResult<PathBuf> {
    let path = path.as_ref();
    let base = destination.as_ref();
    if smart || overwrite == OverwritePolicy::Rename {
        return load_archive(path.to_owned(), options)?.extract_to(base, smart, overwrite, options);
    }
    extract_archive_path(
        path,
        base.to_owned(),
        BTreeSet::new(),
        overwrite,
        false,
        options,
    )?;
    Ok(base.to_owned())
}

impl LoadedArchive {
    /// Total size of regular files, if known for every file and representable.
    #[must_use]
    pub fn unpacked_size(&self) -> Option<u64> {
        self.entries
            .iter()
            .filter(|entry| entry.kind == EntryKind::File)
            .try_fold(0_u64, |sum, entry| sum.checked_add(entry.size?))
    }

    /// Extracts all entries using this listing for destination planning.
    /// The caller can inspect the size first without listing the archive twice.
    pub fn extract_to(
        &self,
        base: &Path,
        smart: bool,
        overwrite: OverwritePolicy,
        options: &ArchiveOptions,
    ) -> ArchiveResult<PathBuf> {
        let selected = BTreeSet::new();
        let layout = plan_extract_layout(
            self,
            &selected,
            base,
            smart,
            overwrite == OverwritePolicy::Rename,
        )?;
        extract_archive_path(
            &self.path,
            layout.destination,
            selected,
            overwrite,
            false,
            options,
        )?;
        // Match the direct path used by extract_with_options without a listing.
        if smart || overwrite == OverwritePolicy::Rename {
            Ok(layout.root)
        } else {
            Ok(base.to_owned())
        }
    }
}

/// Resolves a writable handler, preferring primary filename extensions.
///
/// # Errors
///
/// Returns an error when there is no unique matching writable handler.
pub fn creation_format_for_path(
    engine: &ArchiveEngine,
    path: &Path,
) -> ArchiveResult<ArchiveFormatId> {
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
