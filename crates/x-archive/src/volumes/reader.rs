//! Seek across numbered files without joining them on disk or keeping them all open.

use super::{base_path, parts};
use format7z::{ArchiveError, ArchiveResult, ReadSeek};
use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

pub(crate) fn open(path: &Path) -> ArchiveResult<Box<dyn ReadSeek>> {
    let Some(base) = base_path(path) else {
        return Ok(Box::new(File::open(path)?));
    };
    let mut volumes = Vec::new();
    let mut len = 0_u64;
    let width = path.extension().unwrap_or_default().len();
    for (index, (n, part)) in parts(&base)?.into_iter().enumerate() {
        let expected = index as u64 + 1;
        if n != expected {
            if n < expected {
                return Err(ArchiveError::invalid_input("duplicate volume number"));
            }
            return Err(ArchiveError::VolumeNotFound(
                base.with_added_extension(format!("{expected:0width$}"))
                    .display()
                    .to_string(),
            ));
        }
        let metadata = part.symlink_metadata()?;
        if !metadata.is_file() || metadata.len() == 0 {
            return Err(ArchiveError::DataError(format!(
                "invalid volume: {}",
                part.display()
            )));
        }
        volumes.push((len, part));
        len = len
            .checked_add(metadata.len())
            .ok_or_else(|| ArchiveError::invalid_input("volume set too large"))?;
    }
    if volumes.is_empty() {
        return Err(ArchiveError::VolumeNotFound(path.display().to_string()));
    }
    let mut reader = VolumeReader {
        volumes,
        len,
        position: 0,
        current: None,
    };
    if base
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
    {
        reader.check_zip_end()?;
    }
    Ok(Box::new(reader))
}

struct VolumeReader {
    volumes: Vec<(u64, PathBuf)>,
    len: u64,
    position: u64,
    current: Option<(usize, File)>,
}

impl VolumeReader {
    // The ZIP handler can list local headers from a truncated first part.
    // Look for the end record plus its variable-length comment across parts.
    fn check_zip_end(&mut self) -> ArchiveResult<()> {
        const RECORD: usize = 22;
        let tail_len = self.len.min((RECORD + u16::MAX as usize) as u64) as usize;
        let mut tail = vec![0; tail_len];
        self.seek(SeekFrom::End(-(tail_len as i64)))?;
        self.read_exact(&mut tail)?;
        self.rewind()?;
        let complete = tail.windows(RECORD).enumerate().rev().any(|(i, record)| {
            record.starts_with(b"PK\x05\x06")
                && i + RECORD + usize::from(u16::from_le_bytes([record[20], record[21]]))
                    == tail_len
        });
        if !complete {
            return Err(ArchiveError::DataError(
                "missing or damaged final ZIP volume".into(),
            ));
        }
        Ok(())
    }
}

impl Read for VolumeReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.position >= self.len || buf.is_empty() {
            return Ok(0);
        }
        let index = self
            .volumes
            .partition_point(|(start, _)| *start <= self.position)
            - 1;
        let (start, path) = &self.volumes[index];
        let end = self
            .volumes
            .get(index + 1)
            .map_or(self.len, |(offset, _)| *offset);
        let file = match &mut self.current {
            Some((i, file)) if *i == index => file,
            slot => &mut slot.insert((index, File::open(path)?)).1,
        };
        file.seek(SeekFrom::Start(self.position - start))?;
        let limit = (end - self.position).min(buf.len() as u64) as usize;
        let count = file.read(&mut buf[..limit])?;
        if count == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "volume truncated",
            ));
        }
        self.position += count as u64;
        Ok(count)
    }
}

impl Seek for VolumeReader {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let next = match to {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::End(delta) => self.len.checked_add_signed(delta),
            SeekFrom::Current(delta) => self.position.checked_add_signed(delta),
        };
        self.position = next
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid volume offset"))?;
        Ok(self.position)
    }
}
