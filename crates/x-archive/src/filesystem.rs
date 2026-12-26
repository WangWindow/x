#![doc = "Filesystem adapters for x archive operations."]
#![deny(unsafe_code)]

use std::collections::HashSet;
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use format7z::{
    ArchiveEntry, ArchiveError, ArchiveResult, EntryId, EntryKind, EntryName, EntryOutcome,
    EntrySink, EntrySinkDecision, EntrySource, OperationContext, ReadSeek, VolumeProvider,
};

use crate::policy::{ExtractionPolicy, LinkPolicy, MetadataPolicy, SpecialFilePolicy};

static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(0);

/// Resolves a user-selected split volume to the archive's primary file.
///
/// Format7zF opens sibling volumes by name after the primary file has been
/// opened. The caller still needs to open the primary volume first, so this
/// helper handles the common `.7z.002`, `.z01`, `.part2.rar`, `.r00`, and
/// numeric `.002` entry points.
#[must_use]
pub fn resolve_split_archive_path(path: impl AsRef<Path>) -> PathBuf {
    let path = path.as_ref();
    let Some(file_name) = path.file_name().and_then(|name| name.to_str()) else {
        return path.to_owned();
    };
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let Some(primary_name) = primary_volume_name(file_name) else {
        return path.to_owned();
    };
    let candidate = parent.join(primary_name);
    if candidate.is_file() {
        return candidate;
    }
    // At part 1000 a three-digit series grows by one digit.
    if let Some(base) = crate::volumes::base_path(path) {
        let first = crate::volumes::first_volume_path(base);
        if first.is_file() {
            return first;
        }
    }
    path.to_owned()
}

/// Opens sibling files requested by the native split-archive callback.
#[derive(Clone, Debug)]
pub struct FileVolumeProvider {
    archive: PathBuf,
}

impl FileVolumeProvider {
    /// Creates a provider rooted beside the given primary archive file.
    #[must_use]
    pub fn new(archive: impl Into<PathBuf>) -> Self {
        Self {
            archive: archive.into(),
        }
    }
}

impl VolumeProvider for FileVolumeProvider {
    fn open_volume(&self, name: &str) -> ArchiveResult<Box<dyn ReadSeek>> {
        let requested = Path::new(name);
        let mut components = requested.components();
        let Some(Component::Normal(file_name)) = components.next() else {
            return Err(ArchiveError::invalid_input(
                "native volume name is not a file name",
            ));
        };
        if components.next().is_some() {
            return Err(ArchiveError::invalid_input(
                "native volume name contains a path",
            ));
        }
        let parent = self.archive.parent().unwrap_or_else(|| Path::new("."));
        let path = parent.join(file_name);
        match File::open(&path) {
            Ok(file) => Ok(Box::new(file)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                Err(ArchiveError::VolumeNotFound(path.display().to_string()))
            }
            Err(error) => Err(error.into()),
        }
    }

    fn archive_name(&self) -> Option<String> {
        self.archive
            .file_name()
            .and_then(|name| name.to_str())
            .map(str::to_owned)
    }
}

fn primary_volume_name(file_name: &str) -> Option<String> {
    let (base, extension) = file_name.rsplit_once('.')?;
    let lower_extension = extension.to_ascii_lowercase();

    if base.to_ascii_lowercase().ends_with(".7z")
        && extension.len() >= 3
        && extension.bytes().all(|byte| byte.is_ascii_digit())
    {
        return Some(format!("{base}.{:0width$}", 1, width = extension.len()));
    }

    if lower_extension.starts_with('z')
        && lower_extension.len() >= 3
        && lower_extension[1..]
            .bytes()
            .all(|byte| byte.is_ascii_digit())
    {
        return Some(format!("{base}.zip"));
    }

    if let Some(marker) = file_name.to_ascii_lowercase().rfind(".part") {
        let prefix = &file_name[..marker];
        let suffix = &file_name[marker + ".part".len()..];
        if let Some((number, extension)) = suffix.rsplit_once('.')
            && !number.is_empty()
            && number.bytes().all(|byte| byte.is_ascii_digit())
            && extension.eq_ignore_ascii_case("rar")
        {
            return Some(format!(
                "{prefix}.part{:0width$}.{extension}",
                1,
                width = number.len()
            ));
        }
    }

    if lower_extension.starts_with('r')
        && lower_extension.len() >= 3
        && lower_extension[1..]
            .bytes()
            .all(|byte| byte.is_ascii_digit())
    {
        return Some(format!("{base}.rar"));
    }

    if extension.len() >= 3 && extension.bytes().all(|byte| byte.is_ascii_digit()) {
        return Some(format!("{base}.{:0width$}", 1, width = extension.len()));
    }

    None
}

/// Policy for an existing extraction destination.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum OverwritePolicy {
    /// Refuse to replace an existing path.
    #[default]
    Error,
    /// Replace an existing regular file or link.
    Replace,
    /// Leave an existing path untouched.
    Skip,
    /// Auto-rename conflicting files and top-level folders with a numbered suffix.
    Rename,
}

/// A seekable output file that is published by an atomic rename.
pub struct AtomicFile {
    file: File,
    target: PathBuf,
    temporary: PathBuf,
    committed: bool,
}

impl AtomicFile {
    /// Creates a temporary output file beside the requested target.
    pub fn create(path: impl AsRef<Path>) -> ArchiveResult<Self> {
        let target = path.as_ref().to_owned();
        let parent = target.parent().unwrap_or_else(|| Path::new("."));
        ensure_directory_tree(parent)?;
        if let Ok(metadata) = fs::symlink_metadata(&target)
            && metadata.is_dir()
        {
            return Err(ArchiveError::PolicyViolation(format!(
                "archive output is a directory: {}",
                target.display()
            )));
        }
        let (temporary, file) = create_temporary_file(parent, target.file_name())?;
        Ok(Self {
            file,
            target,
            temporary,
            committed: false,
        })
    }

    /// Reads the same temporary file the encoder wrote, before publication.
    pub(crate) fn verification_reader(&mut self) -> io::Result<&mut File> {
        self.file.flush()?;
        self.file.rewind()?;
        Ok(&mut self.file)
    }

    /// Publish without replacing a path created while the encoder was running.
    pub(crate) fn commit_new(mut self) -> ArchiveResult<()> {
        self.file.flush()?;
        self.file.sync_all()?;
        publish_new(&self.temporary, &self.target)?;
        self.committed = true;
        Ok(())
    }

    /// Flushes and publishes the temporary file at its target path.
    pub fn commit(mut self) -> ArchiveResult<()> {
        self.file.flush()?;
        self.file.sync_all()?;
        fs::rename(&self.temporary, &self.target)?;
        self.committed = true;
        Ok(())
    }
}

#[cfg(target_os = "linux")]
fn publish_new(temporary: &Path, target: &Path) -> io::Result<()> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    renameat_with(CWD, temporary, CWD, target, RenameFlags::NOREPLACE)?;
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn publish_new(temporary: &Path, target: &Path) -> io::Result<()> {
    fs::hard_link(temporary, target)?;
    fs::remove_file(temporary)
}

impl Write for AtomicFile {
    fn write(&mut self, buffer: &[u8]) -> std::io::Result<usize> {
        self.file.write(buffer)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.file.flush()
    }
}

impl Seek for AtomicFile {
    fn seek(&mut self, position: SeekFrom) -> std::io::Result<u64> {
        self.file.seek(position)
    }
}

impl Drop for AtomicFile {
    fn drop(&mut self) {
        if !self.committed {
            let _ = fs::remove_file(&self.temporary);
        }
    }
}

#[derive(Clone)]
struct SourceItem {
    path: PathBuf,
    entry: ArchiveEntry,
}

/// A deterministic filesystem-backed archive source.
pub struct FileSystemSource {
    items: Vec<SourceItem>,
    cursor: usize,
    symlinks_skipped: u64,
}

impl FileSystemSource {
    /// Creates a source for one file or a recursively walked directory.
    pub fn new(path: impl AsRef<Path>) -> ArchiveResult<Self> {
        Self::from_paths([path.as_ref().to_owned()])
    }

    /// Creates one deterministic source from several files or directories.
    ///
    /// A symbolic link passed as a root is rejected. Links encountered inside
    /// directories are omitted and counted by [Self::symlinks_skipped].
    pub fn from_paths(paths: impl IntoIterator<Item = PathBuf>) -> ArchiveResult<Self> {
        let mut roots = paths.into_iter().collect::<Vec<_>>();
        if roots.is_empty() {
            return Err(ArchiveError::InvalidInput(
                "at least one archive source is required".to_owned(),
            ));
        }
        roots.sort_by(|left, right| {
            source_name(left)
                .unwrap_or_default()
                .cmp(&source_name(right).unwrap_or_default())
                .then_with(|| left.cmp(right))
        });

        let mut items = Vec::new();
        let mut symlinks_skipped = 0;
        let mut next_id = 0_u64;
        let mut root_names = HashSet::new();
        for path in roots {
            let metadata = source_metadata(&path)?;
            let root_name = source_name(&path)?;
            if !root_names.insert(root_name.clone()) {
                return Err(ArchiveError::InvalidInput(format!(
                    "source root name is duplicated: {root_name}"
                )));
            }
            let root_entry_name = EntryName::parse(root_name)?;
            if metadata.is_file() {
                items.push(SourceItem {
                    path,
                    entry: entry_from_metadata(
                        next_entry_id(&mut next_id)?,
                        root_entry_name,
                        EntryKind::File,
                        &metadata,
                    ),
                });
            } else if metadata.is_dir() {
                items.push(SourceItem {
                    path: path.clone(),
                    entry: entry_from_metadata(
                        next_entry_id(&mut next_id)?,
                        root_entry_name.clone(),
                        EntryKind::Directory,
                        &metadata,
                    ),
                });
                symlinks_skipped +=
                    collect_directory(&path, &root_entry_name, &mut next_id, &mut items)?;
            } else {
                return Err(ArchiveError::Unsupported(format!(
                    "source path is not a regular file or directory: {}",
                    path.display()
                )));
            }
        }
        Ok(Self {
            items,
            cursor: 0,
            symlinks_skipped,
        })
    }

    /// Number of symbolic links skipped while walking the selected directories.
    #[must_use]
    pub fn symlinks_skipped(&self) -> u64 {
        self.symlinks_skipped
    }
}

impl EntrySource for FileSystemSource {
    fn next(&mut self, context: &OperationContext) -> ArchiveResult<Option<ArchiveEntry>> {
        context.check_cancelled()?;
        let item = self.items.get(self.cursor).cloned();
        if item.is_some() {
            self.cursor += 1;
        }
        Ok(item.map(|item| item.entry))
    }

    fn open<'a>(
        &'a mut self,
        entry: &ArchiveEntry,
        _context: &OperationContext,
    ) -> ArchiveResult<Box<dyn Read + 'a>> {
        if entry.kind != EntryKind::File {
            return Err(ArchiveError::InvalidInput(format!(
                "only regular files have content: {}",
                entry.name
            )));
        }
        let item = self
            .items
            .iter()
            .find(|item| item.entry.id == entry.id)
            .ok_or_else(|| {
                ArchiveError::InvalidInput("entry does not belong to this source".to_owned())
            })?;
        Ok(Box::new(File::open(&item.path)?))
    }
}

struct PendingFile {
    temporary: PathBuf,
    destination: PathBuf,
}

/// A filesystem-backed extraction sink with path and overwrite policies.
pub struct FileSystemSink {
    destination: PathBuf,
    overwrite: OverwritePolicy,
    policy: ExtractionPolicy,
    /// Renamed directories and files, keyed by their original archive name.
    renames: Vec<(String, String)>,
    /// Top-level names already established, so later children do not rename them again.
    established_top_level: HashSet<String>,
    pending_file: Option<PendingFile>,
    pending_directory: Option<PathBuf>,
}

impl FileSystemSink {
    /// Creates a sink rooted at `destination`.
    pub fn new(destination: impl Into<PathBuf>) -> Self {
        Self {
            destination: destination.into(),
            overwrite: OverwritePolicy::default(),
            policy: ExtractionPolicy::default(),
            renames: Vec::new(),
            established_top_level: HashSet::new(),
            pending_file: None,
            pending_directory: None,
        }
    }

    /// Sets the existing-path policy.
    #[must_use]
    pub const fn with_overwrite(mut self, overwrite: OverwritePolicy) -> Self {
        self.overwrite = overwrite;
        self
    }

    /// Sets the extraction safety policy.
    #[must_use]
    pub const fn with_policy(mut self, policy: ExtractionPolicy) -> Self {
        self.policy = policy;
        self
    }

    /// Removes an unfinished temporary file, if any.
    pub fn finalize(&mut self) -> ArchiveResult<()> {
        self.cleanup_pending_file();
        self.pending_directory = None;
        Ok(())
    }

    fn path_for(&self, name: &str) -> PathBuf {
        let mut path = self.destination.clone();
        for component in name.split('/') {
            path.push(component);
        }
        path
    }

    /// Applies the longest matching directory or file rename to an archive name.
    fn mapped_name(&self, name: &str) -> String {
        let mut best: Option<&(String, String)> = None;
        for rename in &self.renames {
            let from = &rename.0;
            let matches = name == from
                || name
                    .strip_prefix(from)
                    .is_some_and(|rest| rest.starts_with('/'));
            if matches && best.is_none_or(|best| from.len() > best.0.len()) {
                best = Some(rename);
            }
        }
        best.map_or_else(
            || name.to_owned(),
            |(from, to)| format!("{to}{}", &name[from.len()..]),
        )
    }

    /// Returns `name` or the first numbered variant that is free on disk.
    fn unique_name(&self, name: &str, directory: bool) -> String {
        if !path_exists(&self.path_for(name)) {
            return name.to_owned();
        }
        for index in 1..10_000 {
            let candidate = numbered_name(name, index, directory);
            if !path_exists(&self.path_for(&candidate)) {
                return candidate;
            }
        }
        name.to_owned()
    }

    fn record_rename(&mut self, original: &str, mapped: &str) {
        if original == mapped {
            return;
        }
        self.renames.retain(|(from, _)| from != original);
        self.renames.push((original.to_owned(), mapped.to_owned()));
    }

    /// Renames a conflicting top-level folder before its children are written.
    fn map_top_level_parent(&mut self, entry: &ArchiveEntry) {
        if self.overwrite != OverwritePolicy::Rename {
            return;
        }
        let name = entry.name.as_str();
        let Some((first, _)) = name.split_once('/') else {
            return;
        };
        if !self.established_top_level.insert(first.to_owned()) {
            return;
        }
        if self.renames.iter().any(|(from, _)| from == first) {
            return;
        }
        if !path_exists(&self.path_for(first)) {
            return;
        }
        let mapped = self.mapped_name(first);
        let renamed = self.unique_name(&mapped, true);
        self.record_rename(first, &renamed);
    }

    fn cleanup_pending_file(&mut self) {
        if let Some(pending) = self.pending_file.take() {
            let _ = fs::remove_file(pending.temporary);
        }
    }

    fn ensure_idle(&self) -> ArchiveResult<()> {
        if self.pending_file.is_some() || self.pending_directory.is_some() {
            Err(ArchiveError::Internal(
                "filesystem sink received a new entry before finishing the previous one".to_owned(),
            ))
        } else {
            Ok(())
        }
    }
}

impl EntrySink for FileSystemSink {
    fn begin<'a>(
        &'a mut self,
        entry: &ArchiveEntry,
        context: &OperationContext,
    ) -> ArchiveResult<EntrySinkDecision<'a>> {
        self.ensure_idle()?;
        context.validate_entry(entry)?;
        self.map_top_level_parent(entry);
        let mapped = self.mapped_name(entry.name.as_str());
        let mut destination = self.path_for(&mapped);
        match entry.kind {
            EntryKind::File => {
                ensure_directory_tree(destination.parent().unwrap_or_else(|| Path::new(".")))?;
                if path_exists(&destination) {
                    match self.overwrite {
                        OverwritePolicy::Error => {
                            return Err(existing_path_error(&destination));
                        }
                        OverwritePolicy::Skip => return Ok(EntrySinkDecision::Skip),
                        OverwritePolicy::Replace => {
                            if fs::symlink_metadata(&destination)?.is_dir() {
                                return Err(ArchiveError::PolicyViolation(format!(
                                    "cannot replace directory with file: {}",
                                    destination.display()
                                )));
                            }
                        }
                        OverwritePolicy::Rename => {
                            let renamed = self.unique_name(&mapped, false);
                            self.record_rename(entry.name.as_str(), &renamed);
                            destination = self.path_for(&renamed);
                            ensure_directory_tree(
                                destination.parent().unwrap_or_else(|| Path::new(".")),
                            )?;
                        }
                    }
                }
                let parent = destination.parent().unwrap_or_else(|| Path::new("."));
                let (temporary, file) = create_temporary_file(parent, destination.file_name())?;
                self.pending_file = Some(PendingFile {
                    temporary,
                    destination,
                });
                Ok(EntrySinkDecision::Write(Box::new(file)))
            }
            EntryKind::Directory => {
                let top_level = !entry.name.as_str().contains('/');
                if top_level {
                    self.established_top_level
                        .insert(entry.name.as_str().to_owned());
                }
                let already_renamed = self
                    .renames
                    .iter()
                    .any(|(from, _)| from == entry.name.as_str());
                if self.overwrite == OverwritePolicy::Rename
                    && !already_renamed
                    && path_exists(&destination)
                {
                    let is_directory =
                        fs::symlink_metadata(&destination).is_ok_and(|metadata| metadata.is_dir());
                    if top_level || !is_directory {
                        let renamed = self.unique_name(&mapped, true);
                        self.record_rename(entry.name.as_str(), &renamed);
                        destination = self.path_for(&renamed);
                    }
                }
                ensure_directory_entry(&destination, self.overwrite)?;
                self.pending_directory = Some(destination);
                Ok(EntrySinkDecision::MetadataOnly)
            }
            EntryKind::Symlink => {
                if self.policy.links != LinkPolicy::Preserve {
                    return Err(ArchiveError::PolicyViolation(format!(
                        "symbolic link extraction is disabled: {}",
                        entry.name
                    )));
                }
                if self.overwrite == OverwritePolicy::Rename && path_exists(&destination) {
                    let renamed = self.unique_name(&mapped, false);
                    self.record_rename(entry.name.as_str(), &renamed);
                    destination = self.path_for(&renamed);
                }
                let target = entry.link_target.as_deref().ok_or_else(|| {
                    ArchiveError::InvalidInput("symbolic link has no target".to_owned())
                })?;
                let target = EntryName::parse(target)?;
                let target = self.mapped_name(target.as_str());
                prepare_link_destination(&destination, self.overwrite)?;
                ensure_directory_tree(destination.parent().unwrap_or_else(|| Path::new(".")))?;
                #[cfg(unix)]
                std::os::unix::fs::symlink(target.as_str(), &destination)?;
                #[cfg(not(unix))]
                return Err(ArchiveError::Unsupported(
                    "symbolic link extraction is unavailable on this platform".to_owned(),
                ));
                Ok(EntrySinkDecision::MetadataOnly)
            }
            EntryKind::Hardlink => {
                if self.policy.links != LinkPolicy::Preserve {
                    return Err(ArchiveError::PolicyViolation(format!(
                        "hard link extraction is disabled: {}",
                        entry.name
                    )));
                }
                if self.overwrite == OverwritePolicy::Rename && path_exists(&destination) {
                    let renamed = self.unique_name(&mapped, false);
                    self.record_rename(entry.name.as_str(), &renamed);
                    destination = self.path_for(&renamed);
                }
                let target = entry.link_target.as_deref().ok_or_else(|| {
                    ArchiveError::InvalidInput("hard link has no target".to_owned())
                })?;
                let target_name = EntryName::parse(target)?;
                let target_mapped = self.mapped_name(target_name.as_str());
                let target_path = self.path_for(&target_mapped);
                prepare_link_destination(&destination, self.overwrite)?;
                fs::hard_link(target_path, destination)?;
                Ok(EntrySinkDecision::MetadataOnly)
            }
            EntryKind::Special => {
                if self.policy.special_files == SpecialFilePolicy::Reject {
                    Err(ArchiveError::PolicyViolation(format!(
                        "special-file extraction is disabled: {}",
                        entry.name
                    )))
                } else {
                    Err(ArchiveError::Unsupported(
                        "creating special files is not implemented by the filesystem adapter"
                            .to_owned(),
                    ))
                }
            }
        }
    }

    fn finish(
        &mut self,
        entry: &ArchiveEntry,
        outcome: EntryOutcome,
        _context: &OperationContext,
    ) -> ArchiveResult<()> {
        match outcome {
            EntryOutcome::Written { .. } => {
                if let Some(pending) = self.pending_file.take() {
                    let result = match self.overwrite {
                        OverwritePolicy::Replace => {
                            fs::rename(&pending.temporary, &pending.destination)
                        }
                        _ => publish_new(&pending.temporary, &pending.destination),
                    };
                    if let Err(error) = result {
                        let _ = fs::remove_file(&pending.temporary);
                        return Err(error.into());
                    }
                    apply_metadata(&pending.destination, entry, &self.policy)?;
                } else if let Some(directory) = self.pending_directory.take() {
                    apply_metadata(&directory, entry, &self.policy)?;
                }
            }
            EntryOutcome::Skipped => {
                self.cleanup_pending_file();
                self.pending_directory = None;
            }
            EntryOutcome::Failed => {
                self.cleanup_pending_file();
                self.pending_directory = None;
            }
        }
        Ok(())
    }
}

impl Drop for FileSystemSink {
    fn drop(&mut self) {
        self.cleanup_pending_file();
    }
}

fn source_metadata(source: &Path) -> ArchiveResult<Metadata> {
    // A trailing slash would force the OS to resolve a directory link.
    let metadata = fs::symlink_metadata(source.components().as_path())?;
    if metadata.file_type().is_symlink() {
        return Err(ArchiveError::PathViolation(format!(
            "source path is a symbolic link, select its target directly: {}",
            source.display()
        )));
    }
    Ok(metadata)
}

/// Rejects output paths that would overwrite the source or be created below a source directory.
pub fn validate_output_path(source: &Path, output: &Path) -> ArchiveResult<()> {
    let source_metadata = source_metadata(source)?;
    let source = fs::canonicalize(source)?;
    let output = canonicalize_or_append(output)?;
    if source == output || (source_metadata.is_dir() && output.starts_with(&source)) {
        return Err(ArchiveError::PolicyViolation(format!(
            "archive output must not be the source or one of its children: {}",
            output.display()
        )));
    }
    Ok(())
}

fn collect_directory(
    directory: &Path,
    prefix: &EntryName,
    next_id: &mut u64,
    items: &mut Vec<SourceItem>,
) -> ArchiveResult<u64> {
    let mut symlinks_skipped = 0;
    let mut children = fs::read_dir(directory)?.collect::<Result<Vec<_>, _>>()?;
    children.sort_by_key(|entry| entry.file_name());
    for child in children {
        let path = child.path();
        let metadata = fs::symlink_metadata(&path)?;
        if metadata.file_type().is_symlink() {
            // Never resolve a target during traversal, even to check if it exists.
            symlinks_skipped += 1;
            continue;
        }
        let child_name = child.file_name().into_string().map_err(|_| {
            ArchiveError::InvalidInput("source filename is not valid UTF-8".to_owned())
        })?;
        let name = EntryName::parse(format!("{prefix}/{child_name}"))?;
        let kind = if metadata.is_dir() {
            EntryKind::Directory
        } else if metadata.is_file() {
            EntryKind::File
        } else {
            return Err(ArchiveError::Unsupported(format!(
                "source contains a non-regular entry: {}",
                path.display()
            )));
        };
        items.push(SourceItem {
            path: path.clone(),
            entry: entry_from_metadata(next_entry_id(next_id)?, name.clone(), kind, &metadata),
        });
        if kind == EntryKind::Directory {
            symlinks_skipped += collect_directory(&path, &name, next_id, items)?;
        }
    }
    Ok(symlinks_skipped)
}

fn entry_from_metadata(
    id: EntryId,
    name: EntryName,
    kind: EntryKind,
    metadata: &Metadata,
) -> ArchiveEntry {
    let mut entry = ArchiveEntry::new(id, name, kind);
    if kind == EntryKind::File {
        entry.size = Some(metadata.len());
    }
    entry.modified = metadata.modified().ok();
    entry.accessed = metadata.accessed().ok();
    entry.created = metadata.created().ok();
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        entry.attributes = Some(metadata.mode() as u64);
        entry.posix_attributes = Some(metadata.mode() as u64);
    }
    entry
}

fn next_entry_id(next_id: &mut u64) -> ArchiveResult<EntryId> {
    let id = EntryId::new(*next_id);
    *next_id = next_id
        .checked_add(1)
        .ok_or_else(|| ArchiveError::ResourceLimit {
            kind: format7z::ResourceLimitKind::Entries,
            message: "source entry identifier overflowed".to_owned(),
        })?;
    Ok(id)
}

fn source_name(path: &Path) -> ArchiveResult<String> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !matches!(*name, "." | "..") && !name.is_empty())
        .unwrap_or("content");
    Ok(name.to_owned())
}

fn ensure_directory_entry(path: &Path, overwrite: OverwritePolicy) -> ArchiveResult<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => Ok(()),
        Ok(metadata) => match overwrite {
            OverwritePolicy::Error => Err(existing_path_error(path)),
            OverwritePolicy::Skip => Ok(()),
            OverwritePolicy::Rename => {
                if metadata.is_dir() {
                    Ok(())
                } else {
                    Err(existing_path_error(path))
                }
            }
            OverwritePolicy::Replace => {
                if metadata.is_dir() {
                    return Err(ArchiveError::PolicyViolation(format!(
                        "cannot replace symbolic directory: {}",
                        path.display()
                    )));
                }
                fs::remove_file(path)?;
                ensure_directory_tree(path)
            }
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => ensure_directory_tree(path),
        Err(error) => Err(error.into()),
    }
}

fn prepare_link_destination(path: &Path, overwrite: OverwritePolicy) -> ArchiveResult<()> {
    if !path_exists(path) {
        return Ok(());
    }
    match overwrite {
        OverwritePolicy::Error => Err(existing_path_error(path)),
        OverwritePolicy::Skip => Err(ArchiveError::PolicyViolation(format!(
            "link destination already exists and cannot be selected: {}",
            path.display()
        ))),
        OverwritePolicy::Rename | OverwritePolicy::Replace => {
            let metadata = fs::symlink_metadata(path)?;
            if metadata.is_dir() {
                return Err(ArchiveError::PolicyViolation(format!(
                    "cannot replace directory with link: {}",
                    path.display()
                )));
            }
            fs::remove_file(path)?;
            Ok(())
        }
    }
}

fn apply_metadata(
    path: &Path,
    entry: &ArchiveEntry,
    policy: &ExtractionPolicy,
) -> ArchiveResult<()> {
    if policy.metadata != MetadataPolicy::RestoreSafe {
        return Ok(());
    }
    #[cfg(unix)]
    if let Some(mode) = entry.posix_attributes {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode((mode as u32) & 0o7777))?;
    }
    if let Some(modified) = entry.modified {
        let times = fs::FileTimes::new().set_modified(modified);
        File::open(path)?.set_times(times)?;
    }
    Ok(())
}

fn path_exists(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

fn numbered_name(name: &str, index: u32, directory: bool) -> String {
    let (parent, file_name) = name.rsplit_once('/').unwrap_or(("", name));
    let numbered = if directory {
        format!("{file_name}_{index}")
    } else {
        let path = Path::new(file_name);
        match (path.file_stem(), path.extension()) {
            (Some(stem), Some(extension)) if !stem.is_empty() && !extension.is_empty() => {
                format!(
                    "{}_{index}.{}",
                    stem.to_string_lossy(),
                    extension.to_string_lossy()
                )
            }
            _ => format!("{file_name}_{index}"),
        }
    };
    if parent.is_empty() {
        numbered
    } else {
        format!("{parent}/{numbered}")
    }
}

fn existing_path_error(path: &Path) -> ArchiveError {
    ArchiveError::PolicyViolation(format!("destination already exists: {}", path.display()))
}

fn ensure_directory_tree(path: &Path) -> ArchiveResult<()> {
    let mut current = PathBuf::new();
    for component in path.components() {
        current.push(component.as_os_str());
        match fs::symlink_metadata(&current) {
            Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => {}
            Ok(_) => {
                return Err(ArchiveError::PathViolation(format!(
                    "path component is not a directory: {}",
                    current.display()
                )));
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                fs::create_dir(&current)?;
            }
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

fn create_temporary_file(
    parent: &Path,
    file_name: Option<&std::ffi::OsStr>,
) -> ArchiveResult<(PathBuf, File)> {
    let base = file_name
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .unwrap_or("archive");
    for _ in 0..32 {
        let id = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
        let temporary = parent.join(format!(".{base}.x-{id}.tmp"));
        match OpenOptions::new()
            .create_new(true)
            .read(true)
            .write(true)
            .open(&temporary)
        {
            Ok(file) => return Ok((temporary, file)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error.into()),
        }
    }
    Err(ArchiveError::Io(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "could not allocate a unique temporary file",
    )))
}

fn canonicalize_or_append(path: &Path) -> ArchiveResult<PathBuf> {
    let absolute = if path.is_absolute() {
        path.to_owned()
    } else {
        std::env::current_dir()?.join(path)
    };
    let mut missing = Vec::new();
    let mut cursor = absolute.clone();
    while fs::symlink_metadata(&cursor).is_err() {
        let Some(name) = cursor.file_name() else {
            return Ok(absolute);
        };
        missing.push(name.to_owned());
        if !cursor.pop() {
            return Ok(absolute);
        }
    }
    let mut result = fs::canonicalize(cursor)?;
    for component in missing.iter().rev() {
        result.push(component);
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::{Read as _, Write as _};
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::{
        FileSystemSink, FileSystemSource, FileVolumeProvider, OverwritePolicy,
        resolve_split_archive_path,
    };
    use format7z::{
        ArchiveEntry, EntryId, EntryKind, EntryName, EntryOutcome, EntrySink, EntrySinkDecision,
        EntrySource, OperationContext, VolumeProvider,
    };

    fn temp_root(label: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock should be after epoch")
            .as_nanos();
        std::env::temp_dir().join(format!("x-{label}-{}-{nanos}", std::process::id()))
    }

    #[test]
    fn automatic_publication_preserves_a_late_conflict() {
        let root = temp_root("late-conflict");
        let target = root.join("archive.zip");
        let output = super::AtomicFile::create(&target).unwrap();
        fs::write(&target, b"keep me").unwrap();
        assert!(output.commit_new().is_err());
        assert_eq!(fs::read(&target).unwrap(), b"keep me");
        assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn multi_root_source_is_sorted_and_uses_each_basename() {
        let root = temp_root("multi-root");
        fs::create_dir_all(&root).expect("test root should be created");
        let second = root.join("zeta.txt");
        let first = root.join("alpha.txt");
        fs::write(&second, b"z").expect("second source should be written");
        fs::write(&first, b"a").expect("first source should be written");

        let mut source =
            FileSystemSource::from_paths([second, first]).expect("sources should be accepted");
        let context = OperationContext::new();
        let names = [source.next(&context), source.next(&context)]
            .into_iter()
            .map(|entry| {
                entry
                    .expect("source read should succeed")
                    .expect("entry should exist")
            })
            .map(|entry| entry.name.to_string())
            .collect::<Vec<_>>();
        assert_eq!(names, ["alpha.txt", "zeta.txt"]);

        fs::remove_dir_all(root).expect("test root should be removed");
    }

    #[test]
    fn duplicate_multi_root_names_are_rejected_before_iteration() {
        let root = temp_root("duplicate-root");
        let left = root.join("left");
        let right = root.join("right");
        fs::create_dir_all(&left).expect("left should be created");
        fs::create_dir_all(&right).expect("right should be created");
        let left_file = left.join("same.txt");
        let right_file = right.join("same.txt");
        fs::write(&left_file, b"left").expect("left source should be written");
        fs::write(&right_file, b"right").expect("right source should be written");

        assert!(FileSystemSource::from_paths([left_file, right_file]).is_err());
        fs::remove_dir_all(root).expect("test root should be removed");
    }

    #[test]
    fn split_volume_entry_points_resolve_to_the_primary_file() {
        let root = temp_root("split-path");
        fs::create_dir_all(&root).expect("test root should be created");
        for name in ["data.7z.001", "data.7z.002", "data.zip", "data.z01"] {
            fs::write(root.join(name), []).expect("volume should be written");
        }
        fs::write(root.join("backup.part1.rar"), []).expect("volume should be written");
        fs::write(root.join("backup.part2.rar"), []).expect("volume should be written");

        assert_eq!(
            resolve_split_archive_path(root.join("data.7z.002")),
            root.join("data.7z.001")
        );
        assert_eq!(
            resolve_split_archive_path(root.join("data.z01")),
            root.join("data.zip")
        );
        assert_eq!(
            resolve_split_archive_path(root.join("backup.part2.rar")),
            root.join("backup.part1.rar")
        );

        fs::remove_dir_all(root).expect("test root should be removed");
    }

    #[test]
    fn volume_provider_opens_only_a_sibling_file() {
        let root = temp_root("volume-provider");
        fs::create_dir_all(&root).expect("test root should be created");
        let archive = root.join("data.zip");
        let volume = root.join("data.z01");
        fs::write(&archive, []).expect("archive should be written");
        fs::write(&volume, b"volume").expect("volume should be written");

        let provider = FileVolumeProvider::new(&archive);
        let mut reader = provider
            .open_volume("data.z01")
            .expect("sibling volume should open");
        let mut content = String::new();
        reader
            .read_to_string(&mut content)
            .expect("volume should be readable");
        assert_eq!(content, "volume");
        assert!(provider.open_volume("../data.z01").is_err());

        fs::remove_dir_all(root).expect("test root should be removed");
    }

    #[test]
    fn rename_policy_renames_the_root_and_conflicting_files() {
        let root = temp_root("rename-policy");
        fs::create_dir_all(root.join("xxx")).expect("existing root");
        fs::write(root.join("xxx/old.txt"), b"old").expect("existing file");
        fs::write(root.join("file.txt"), b"old").expect("existing loose file");

        let context = OperationContext::new();
        let mut sink = FileSystemSink::new(&root).with_overwrite(OverwritePolicy::Rename);

        let directory = ArchiveEntry::new(
            EntryId::new(1),
            EntryName::new("xxx").expect("directory name"),
            EntryKind::Directory,
        );
        assert!(matches!(
            sink.begin(&directory, &context).expect("directory begin"),
            EntrySinkDecision::MetadataOnly
        ));
        sink.finish(&directory, EntryOutcome::Written { bytes: 0 }, &context)
            .expect("directory finish");

        let nested = ArchiveEntry::file(
            EntryId::new(2),
            EntryName::new("xxx/new.txt").expect("nested name"),
            Some(3),
        );
        {
            let EntrySinkDecision::Write(mut writer) =
                sink.begin(&nested, &context).expect("nested begin")
            else {
                panic!("nested file should receive a writer");
            };
            writer.write_all(b"new").expect("nested content");
        }
        sink.finish(&nested, EntryOutcome::Written { bytes: 3 }, &context)
            .expect("nested finish");

        let loose = ArchiveEntry::file(
            EntryId::new(3),
            EntryName::new("file.txt").expect("loose name"),
            Some(3),
        );
        {
            let EntrySinkDecision::Write(mut writer) =
                sink.begin(&loose, &context).expect("loose begin")
            else {
                panic!("loose file should receive a writer");
            };
            writer.write_all(b"new").expect("loose content");
        }
        sink.finish(&loose, EntryOutcome::Written { bytes: 3 }, &context)
            .expect("loose finish");

        assert_eq!(
            fs::read(root.join("xxx/old.txt")).expect("existing root stays"),
            b"old"
        );
        assert_eq!(
            fs::read(root.join("xxx_1/new.txt")).expect("nested file is renamed"),
            b"new"
        );
        assert_eq!(
            fs::read(root.join("file_1.txt")).expect("loose file is renamed"),
            b"new"
        );
        assert_eq!(
            fs::read(root.join("file.txt")).expect("existing loose file stays"),
            b"old"
        );

        fs::remove_dir_all(root).expect("test root should be removed");
    }

    #[test]
    fn rename_policy_renames_an_implicit_top_level_folder() {
        let root = temp_root("rename-implicit");
        fs::create_dir_all(root.join("yyy")).expect("existing root");
        fs::write(root.join("yyy/old.txt"), b"old").expect("existing file");

        let context = OperationContext::new();
        let mut sink = FileSystemSink::new(&root).with_overwrite(OverwritePolicy::Rename);
        let entry = ArchiveEntry::file(
            EntryId::new(1),
            EntryName::new("yyy/new.txt").expect("file name"),
            Some(3),
        );
        {
            let EntrySinkDecision::Write(mut writer) =
                sink.begin(&entry, &context).expect("file begin")
            else {
                panic!("file should receive a writer");
            };
            writer.write_all(b"new").expect("file content");
        }
        sink.finish(&entry, EntryOutcome::Written { bytes: 3 }, &context)
            .expect("file finish");

        assert_eq!(
            fs::read(root.join("yyy_1/new.txt")).expect("implicit root is renamed"),
            b"new"
        );
        assert_eq!(
            fs::read(root.join("yyy/old.txt")).expect("existing root stays"),
            b"old"
        );

        fs::remove_dir_all(root).expect("test root should be removed");
    }
}
