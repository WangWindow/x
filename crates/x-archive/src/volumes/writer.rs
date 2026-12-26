//! Split the finished, optionally verified stream from the end. Release each
//! copied tail to limit temporary space and publish the entry point last.

use super::parts;
use crate::{ArchiveError, ArchiveResult, AtomicFile, CancellationToken};
use std::{
    fs,
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

#[derive(Default)]
struct Published(Vec<PathBuf>);

impl Drop for Published {
    fn drop(&mut self) {
        for path in &self.0 {
            let _ = fs::remove_file(path);
        }
    }
}

pub(crate) fn publish(
    mut archive: AtomicFile,
    base: &Path,
    size: u64,
    cancel: &CancellationToken,
) -> ArchiveResult<()> {
    if let Some((_, part)) = parts(base)?.first() {
        return Err(ArchiveError::invalid_input(format!(
            "volume already exists: {}",
            part.display()
        )));
    }
    let input = archive.verification_reader()?;
    let mut end = input.metadata()?.len();
    let mut published = Published::default();
    let mut buf = vec![0; 128 * 1024];
    for n in (1..=end.div_ceil(size)).rev() {
        let path = base.with_added_extension(format!("{n:03}"));
        let mut part = AtomicFile::create(&path)?;
        let offset = (n - 1) * size;
        input.seek(SeekFrom::Start(offset))?;
        let mut remaining = end - offset;
        while remaining > 0 {
            if cancel.is_cancelled() {
                return Err(ArchiveError::Cancelled);
            }
            let count = remaining.min(buf.len() as u64) as usize;
            input.read_exact(&mut buf[..count])?;
            part.write_all(&buf[..count])?;
            remaining -= count as u64;
        }
        if cancel.is_cancelled() {
            return Err(ArchiveError::Cancelled);
        }
        part.commit_new()?;
        published.0.push(path);
        input.set_len(offset)?;
        end = offset;
    }
    published.0.clear();
    Ok(())
}
