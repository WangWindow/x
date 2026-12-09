//! High-level archive operations used by the x applications.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use format7z::{
    ArchiveEngine, ArchiveEntry, ArchiveError, ArchiveFormatId, ArchiveResult, CancellationToken,
    CreateOptions, EntryKind, EntryOutcome, EntrySink, EntrySinkDecision, EntryVisitor,
    ExtractOptions, FormatCapability, NoVolumeProvider, OperationContext, OperationReport,
    Password, PasswordProvider, PasswordRequest, ProgressReporter, ResourceLimits, TestOptions,
};

use crate::filesystem::{
    AtomicFile, FileSystemSink, FileSystemSource, FileVolumeProvider, OverwritePolicy,
    resolve_split_archive_path, validate_output_path,
};
use crate::policy::ExtractionPolicy;
use crate::smart_extract::{CollisionPolicy, plan_smart_destination_with_policy};

/// The progress sink shared by one archive operation.
pub type ProgressSink = Arc<dyn ProgressReporter + Send + Sync>;

/// Callbacks and safety settings shared by high-level archive operations.
#[derive(Clone)]
pub struct ArchiveOptions {
    /// Receives progress events.
    pub progress: ProgressSink,
    /// Stops long-running work.
    pub cancellation: CancellationToken,
    /// Answers provider password requests.
    pub password: Arc<dyn PasswordProvider>,
    /// Forces a format instead of detecting one.
    pub format: Option<ArchiveFormatId>,
    /// Decompression resource limits.
    pub limits: ResourceLimits,
    /// Extraction safety policy.
    pub policy: ExtractionPolicy,
}

impl Default for ArchiveOptions {
    fn default() -> Self {
        Self {
            progress: Arc::new(format7z::NoopProgressReporter),
            cancellation: CancellationToken::new(),
            password: Arc::new(format7z::NoPasswordProvider),
            format: None,
            limits: ResourceLimits::default(),
            policy: ExtractionPolicy::default(),
        }
    }
}

impl ArchiveOptions {
    /// Replaces the progress reporter.
    #[must_use]
    pub fn with_progress(mut self, progress: ProgressSink) -> Self {
        self.progress = progress;
        self
    }

    /// Replaces the cancellation token.
    #[must_use]
    pub fn with_cancellation(mut self, cancellation: CancellationToken) -> Self {
        self.cancellation = cancellation;
        self
    }

    /// Replaces the password provider.
    #[must_use]
    pub fn with_password_provider(mut self, password: Arc<dyn PasswordProvider>) -> Self {
        self.password = password;
        self
    }

    /// Forces a format instead of detecting one.
    #[must_use]
    pub fn with_format(mut self, format: Option<ArchiveFormatId>) -> Self {
        self.format = format;
        self
    }

    /// Replaces the resource limits.
    #[must_use]
    pub fn with_limits(mut self, limits: ResourceLimits) -> Self {
        self.limits = limits;
        self
    }

    /// Replaces the extraction safety policy.
    #[must_use]
    pub fn with_policy(mut self, policy: ExtractionPolicy) -> Self {
        self.policy = policy;
        self
    }

    fn context(&self, volumes: Arc<dyn format7z::VolumeProvider>) -> OperationContext {
        OperationContext::new()
            .with_cancellation(self.cancellation.clone())
            .with_password_provider(Arc::clone(&self.password))
            .with_volume_provider(volumes)
            .with_limits(self.limits.clone())
            .with_progress(Arc::clone(&self.progress))
    }
}

/// Metadata loaded from one archive.
#[derive(Clone, Debug)]
pub struct LoadedArchive {
    /// Host path of the archive.
    pub path: PathBuf,
    /// All archive entries in provider order.
    pub entries: Vec<ArchiveEntry>,
    /// Folder prefixes and their immediate children, for a folder tree.
    pub folders: BTreeMap<String, Vec<String>>,
}

/// A writable handler exposed to archive-creation controls.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FormatOption {
    /// Handler identifier.
    pub id: ArchiveFormatId,
    /// Provider display name.
    pub name: String,
    /// Preferred filename extension.
    pub extension: String,
    /// Writable compression methods.
    pub methods: Vec<String>,
}

/// Opens and lists an archive.
pub fn load_archive(path: PathBuf, options: &ArchiveOptions) -> ArchiveResult<LoadedArchive> {
    let path = resolve_split_archive_path(path);
    let engine = load_engine()?;
    let mut archive = File::open(&path)?;
    let volumes = Arc::new(FileVolumeProvider::new(path.clone()));
    let context = options.context(volumes);
    let mut collector = EntryCollector::default();
    if let Some(format) = &options.format {
        engine.list_format(format, &mut archive, &mut collector, &context)?;
    } else {
        engine.list(&mut archive, &context, &mut collector)?;
    }
    let folders = build_folder_map(&collector.entries);
    Ok(LoadedArchive {
        path,
        entries: collector.entries,
        folders,
    })
}

/// Extracts all entries or the selected entry subtrees.
pub fn extract_archive(
    archive: &LoadedArchive,
    destination: PathBuf,
    selected: BTreeSet<String>,
    overwrite: OverwritePolicy,
    restore_metadata: bool,
    options: &ArchiveOptions,
) -> ArchiveResult<OperationReport> {
    let engine = load_engine()?;
    let mut input = File::open(&archive.path)?;
    let volumes = Arc::new(FileVolumeProvider::new(archive.path.clone()));
    let context = options.context(volumes);
    let mut sink = SelectionSink::new(destination, selected, overwrite, options.policy);
    let extract = ExtractOptions {
        restore_metadata,
        ..ExtractOptions::default()
    };
    let report = if let Some(format) = &options.format {
        engine.extract_format(format, &mut input, &mut sink, &extract, &context)?
    } else {
        engine.extract(&mut input, &context, &mut sink, &extract)?
    };
    sink.finalize()?;
    Ok(report)
}

/// Tests all compressed data in an archive.
pub fn test_archive(
    archive: &LoadedArchive,
    options: &ArchiveOptions,
) -> ArchiveResult<OperationReport> {
    let engine = load_engine()?;
    let mut input = File::open(&archive.path)?;
    let volumes = Arc::new(FileVolumeProvider::new(archive.path.clone()));
    let context = options.context(volumes);
    if let Some(format) = &options.format {
        engine.test_format(format, &mut input, &TestOptions::default(), &context)
    } else {
        engine.test(&mut input, &context, &TestOptions::default())
    }
}

/// Tests an archive by path without listing it first.
pub fn test_archive_path(
    path: impl Into<PathBuf>,
    options: &ArchiveOptions,
) -> ArchiveResult<OperationReport> {
    let path = resolve_split_archive_path(path.into());
    let engine = load_engine()?;
    let mut input = File::open(&path)?;
    let volumes = Arc::new(FileVolumeProvider::new(path));
    let context = options.context(volumes);
    if let Some(format) = &options.format {
        engine.test_format(format, &mut input, &TestOptions::default(), &context)
    } else {
        engine.test(&mut input, &context, &TestOptions::default())
    }
}

/// Extracts an archive by path without listing it first.
pub fn extract_archive_path(
    path: impl Into<PathBuf>,
    destination: PathBuf,
    selected: BTreeSet<String>,
    overwrite: OverwritePolicy,
    restore_metadata: bool,
    options: &ArchiveOptions,
) -> ArchiveResult<OperationReport> {
    let path = resolve_split_archive_path(path.into());
    let engine = load_engine()?;
    let mut input = File::open(&path)?;
    let volumes = Arc::new(FileVolumeProvider::new(path));
    let context = options.context(volumes);
    let mut sink = SelectionSink::new(destination, selected, overwrite, options.policy);
    let extract = ExtractOptions {
        restore_metadata,
        ..ExtractOptions::default()
    };
    let report = if let Some(format) = &options.format {
        engine.extract_format(format, &mut input, &mut sink, &extract, &context)?
    } else {
        engine.extract(&mut input, &context, &mut sink, &extract)?
    };
    sink.finalize()?;
    Ok(report)
}

/// Creates an archive from one or more host filesystem roots.
pub fn create_archive(
    sources: Vec<PathBuf>,
    output: PathBuf,
    format: ArchiveFormatId,
    create: CreateOptions,
    test_after: bool,
    options: &ArchiveOptions,
) -> ArchiveResult<OperationReport> {
    for source in &sources {
        validate_output_path(source, &output)?;
    }
    let engine = load_engine()?;
    let mut source = FileSystemSource::from_paths(sources)?;
    let mut archive = AtomicFile::create(&output)?;
    let context = options.context(Arc::new(NoVolumeProvider));
    let test_context = create.password.as_ref().map(|password| {
        context
            .without_progress()
            .with_password_provider(Arc::new(StaticPassword(password.clone())))
    });
    let report = engine.create(&format, &mut source, &mut archive, &create, &context)?;
    archive.commit()?;
    if test_after {
        let mut created = File::open(output)?;
        engine.test(
            &mut created,
            test_context.as_ref().unwrap_or(&context),
            &TestOptions::default(),
        )?;
    }
    Ok(report)
}

/// Detects the archive format from content and filename.
pub fn detect_archive(
    path: impl AsRef<Path>,
    options: &ArchiveOptions,
) -> ArchiveResult<format7z::DetectionResult> {
    let path = resolve_split_archive_path(path);
    let mut archive = File::open(&path)?;
    let hint = format7z::sniff_prefix(&mut archive, Some(&path.to_string_lossy()))?;
    let context = options.context(Arc::new(FileVolumeProvider::new(path)));
    load_engine()?.detect(&mut archive, Some(&hint), &context)
}

/// Returns the destination selected by smart extraction.
pub fn smart_destination(
    archive: &LoadedArchive,
    base: &Path,
    policy: CollisionPolicy,
) -> ArchiveResult<PathBuf> {
    let existing = existing_names(base)?;
    let plan = plan_smart_destination_with_policy(
        &archive_stem(&archive.path),
        &archive.entries,
        &existing,
        policy,
    )?;
    if plan.destination_name.is_empty() {
        Ok(base.to_owned())
    } else {
        Ok(base.join(plan.destination_name))
    }
}

/// Returns writable handlers and their provider-reported methods.
pub fn creation_formats() -> ArchiveResult<Vec<FormatOption>> {
    let engine = load_engine()?;
    let mut formats = engine
        .formats()
        .iter()
        .filter(|descriptor| descriptor.supports(FormatCapability::Create))
        .map(|descriptor| FormatOption {
            id: descriptor.id.clone(),
            name: descriptor.name.clone(),
            extension: descriptor
                .extensions
                .iter()
                .chain(descriptor.add_extensions.iter())
                .map(|extension| extension.trim_start_matches('.'))
                .find(|extension| !extension.is_empty() && *extension != "*")
                .unwrap_or(descriptor.id.as_str())
                .to_owned(),
            methods: descriptor
                .methods
                .iter()
                .filter(|method| method.can_encode)
                .map(|method| method.id.clone())
                .collect(),
        })
        .collect::<Vec<_>>();
    formats.sort_by(|left, right| left.id.cmp(&right.id));
    Ok(formats)
}

fn load_engine() -> ArchiveResult<ArchiveEngine> {
    ArchiveEngine::load().map_err(|error| ArchiveError::backend("Format7zF", error.to_string()))
}

/// Builds `parent prefix -> child folders` from archive entry names.
#[must_use]
pub fn build_folder_map(entries: &[ArchiveEntry]) -> BTreeMap<String, Vec<String>> {
    let mut folders = BTreeSet::new();
    for entry in entries {
        let components = entry.name.as_str().split('/').collect::<Vec<_>>();
        let limit = if entry.kind == EntryKind::Directory {
            components.len()
        } else {
            components.len().saturating_sub(1)
        };
        let mut prefix = String::new();
        for component in components.into_iter().take(limit) {
            if component.is_empty() {
                continue;
            }
            if !prefix.is_empty() {
                prefix.push('/');
            }
            prefix.push_str(component);
            folders.insert(prefix.clone());
        }
    }
    let mut map = BTreeMap::new();
    for folder in folders {
        let parent = folder.rsplit_once('/').map_or("", |(parent, _)| parent);
        map.entry(parent.to_owned())
            .or_insert_with(Vec::new)
            .push(folder);
    }
    map
}

/// A provider that supplies an already known password, used to verify a
/// freshly encrypted archive without asking the user again.
struct StaticPassword(Password);

impl PasswordProvider for StaticPassword {
    fn request(&self, _request: PasswordRequest) -> ArchiveResult<Option<Password>> {
        Ok(Some(self.0.clone()))
    }
}

struct SelectionSink {
    inner: FileSystemSink,
    selected: BTreeSet<String>,
}

impl SelectionSink {
    fn new(
        destination: PathBuf,
        selected: BTreeSet<String>,
        overwrite: OverwritePolicy,
        policy: ExtractionPolicy,
    ) -> Self {
        let inner = FileSystemSink::new(destination)
            .with_overwrite(overwrite)
            .with_policy(policy);
        Self { inner, selected }
    }

    fn includes(&self, name: &str) -> bool {
        if self.selected.is_empty() {
            return true;
        }
        self.selected.iter().any(|selected| {
            same_or_descendant(name, selected) || same_or_descendant(selected, name)
        })
    }

    fn finalize(&mut self) -> ArchiveResult<()> {
        self.inner.finalize()
    }
}

impl EntrySink for SelectionSink {
    fn begin<'a>(
        &'a mut self,
        entry: &ArchiveEntry,
        context: &OperationContext,
    ) -> ArchiveResult<EntrySinkDecision<'a>> {
        if self.includes(entry.name.as_str()) {
            self.inner.begin(entry, context)
        } else {
            Ok(EntrySinkDecision::Skip)
        }
    }

    fn finish(
        &mut self,
        entry: &ArchiveEntry,
        outcome: EntryOutcome,
        context: &OperationContext,
    ) -> ArchiveResult<()> {
        self.inner.finish(entry, outcome, context)
    }
}

#[derive(Default)]
struct EntryCollector {
    entries: Vec<ArchiveEntry>,
}

impl EntryVisitor for EntryCollector {
    fn visit(&mut self, entry: &ArchiveEntry) -> ArchiveResult<()> {
        self.entries.push(entry.clone());
        Ok(())
    }
}

fn existing_names(path: &Path) -> ArchiveResult<HashSet<String>> {
    match fs::read_dir(path) {
        Ok(entries) => entries
            .map(|entry| {
                entry
                    .map(|entry| entry.file_name().to_string_lossy().into_owned())
                    .map_err(ArchiveError::from)
            })
            .collect(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(HashSet::new()),
        Err(error) => Err(error.into()),
    }
}

fn archive_stem(path: &Path) -> String {
    path.file_stem()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .unwrap_or("archive")
        .to_owned()
}

fn same_or_descendant(name: &str, parent: &str) -> bool {
    name == parent
        || name
            .strip_prefix(parent)
            .is_some_and(|remainder| remainder.starts_with('/'))
}

#[cfg(test)]
mod tests {
    use super::{build_folder_map, same_or_descendant};
    use format7z::{ArchiveEntry, EntryId, EntryKind, EntryName};

    #[test]
    fn directory_selection_respects_component_boundaries() {
        assert!(same_or_descendant("docs/readme.md", "docs"));
        assert!(!same_or_descendant("documentation/readme.md", "docs"));
    }

    #[test]
    fn folder_map_contains_implied_directories() {
        let entries = [
            ArchiveEntry::file(
                EntryId::new(1),
                EntryName::new("docs/guide/intro.md").expect("valid name"),
                None,
            ),
            ArchiveEntry::new(
                EntryId::new(2),
                EntryName::new("docs/reference").expect("valid name"),
                EntryKind::Directory,
            ),
        ];
        let folders = build_folder_map(&entries);
        assert_eq!(folders.get(""), Some(&vec!["docs".to_owned()]));
        assert_eq!(
            folders.get("docs"),
            Some(&vec!["docs/guide".to_owned(), "docs/reference".to_owned()])
        );
        assert!(!folders.contains_key("docs/guide"));
    }
}
