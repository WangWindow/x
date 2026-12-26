//! Numbered byte streams such as archive.zip.001. Native ZIP disks (.z01)
//! and RAR sets keep their own formats and use the SDK's volume callbacks.

mod reader;
mod writer;

pub(crate) use reader::open;
pub(crate) use writer::publish;

use format7z::{ArchiveError, ArchiveResult};
use std::{
    fs,
    path::{Path, PathBuf},
};

/// The first file written when creating a numbered archive from a base name.
#[must_use]
pub fn first_volume_path(base: impl AsRef<Path>) -> PathBuf {
    base.as_ref().with_added_extension("001")
}

/// True for numbered ZIP and 7z parts, including the first volume.
#[must_use]
pub fn is_numbered_volume(path: impl AsRef<Path>) -> bool {
    let path = path.as_ref();
    number(path).is_some()
        && path
            .file_stem()
            .and_then(|name| Path::new(name).extension())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("zip") || ext.eq_ignore_ascii_case("7z"))
}

pub(crate) fn base_path(path: &Path) -> Option<PathBuf> {
    is_numbered_volume(path).then(|| path.with_extension(""))
}

fn number(path: &Path) -> Option<u64> {
    let ext = path.extension()?.to_str()?;
    if ext.len() < 3 || !ext.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    ext.parse().ok().filter(|n| *n > 0)
}

fn parts(base: &Path) -> ArchiveResult<Vec<(u64, PathBuf)>> {
    let parent = base
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut parts = Vec::new();
    for entry in fs::read_dir(parent)? {
        let path = entry?.path();
        if path.file_stem() == base.file_name()
            && let Some(n) = number(&path)
        {
            parts.push((n, path));
        }
    }
    parts.sort_unstable_by_key(|(n, _)| *n);
    Ok(parts)
}

pub(crate) fn validate(base: &Path, format: &str, size: u64) -> ArchiveResult<()> {
    if size == 0
        || !matches!(format, "zip" | "7z")
        || !base
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case(format))
    {
        return Err(ArchiveError::invalid_input(
            "numbered output needs a positive volume size and a matching .zip or .7z name",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
