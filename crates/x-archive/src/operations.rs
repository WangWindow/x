//! High-level archive operations used by the x applications.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use format7z::{
    ArchiveEngine, ArchiveEntry, ArchiveError, ArchiveFormatId, ArchiveResult, CancellationToken,
    CreateOptions, EntryKind, EntryOutcome, EntrySink, EntrySinkDecision, EntryVisitor,
    ExtractOptions, FormatCapability, NoVolumeProvider, OperationContext, OperationReport,
    Password, PasswordProvider, PasswordRequest, ProgressReporter, ResourceLimits, TestOptions,
    ThreadBudget,
};

use crate::filesystem::{
    AtomicFile, FileSystemSink, FileSystemSource, FileVolumeProvider, OverwritePolicy,
    resolve_split_archive_path, validate_output_path,
};
use crate::policy::ExtractionPolicy;
use crate::smart_extract::{CollisionPolicy, smart_destination_name};
use crate::volumes;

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
    /// CPU and memory hints for codecs.
    pub thread_budget: ThreadBudget,
    /// Extraction safety policy.
    pub policy: ExtractionPolicy,
}

impl Default for ArchiveOptions {
    fn default() -> Self {
        Self::for_budget(ThreadBudget::default())
    }
}

impl ArchiveOptions {
    /// Uses an existing thread budget without detecting available resources again.
    #[must_use]
    pub fn for_budget(thread_budget: ThreadBudget) -> Self {
        Self {
            progress: Arc::new(format7z::NoopProgressReporter),
            cancellation: CancellationToken::new(),
            password: Arc::new(format7z::NoPasswordProvider),
            format: None,
            limits: ResourceLimits::default(),
            policy: ExtractionPolicy::default(),
            thread_budget,
        }
    }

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

    /// Uses one known password for listing, testing and extracting.
    #[must_use]
    pub fn with_password(self, password: Password) -> Self {
        self.with_password_provider(Arc::new(StaticPassword(password)))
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

    /// Shares a thread budget with all phases, including verification.
    #[must_use]
    pub fn with_thread_budget(mut self, budget: ThreadBudget) -> Self {
        self.thread_budget = budget;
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
            .with_thread_budget(self.thread_budget)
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
    /// Options that can be offered for this handler.
    pub capabilities: Vec<FormatCapability>,
}

fn volume_provider(path: &Path) -> Arc<dyn format7z::VolumeProvider> {
    if volumes::is_numbered_volume(path) {
        Arc::new(NoVolumeProvider)
    } else {
        Arc::new(FileVolumeProvider::new(path))
    }
}

/// Opens and lists an archive.
pub fn load_archive(path: PathBuf, options: &ArchiveOptions) -> ArchiveResult<LoadedArchive> {
    let path = resolve_split_archive_path(path);
    let engine = load_engine()?;
    let mut archive = volumes::open(&path)?;
    let volumes = volume_provider(&path);
    let context = options.context(volumes);
    let mut collector = EntryCollector::default();
    if let Some(format) = &options.format {
        engine.list_format(format, &mut archive, &mut collector, &context)?;
    } else {
        let report = engine.list(&mut archive, &context, &mut collector)?;
        // The permissive Base64 handler accepts short ASCII strings, including
        // damaged archives with no valid header.
        if report
            .format
            .as_ref()
            .is_some_and(|id| id.as_str() == "base64")
            && path.extension().is_some_and(|ext| {
                ext.eq_ignore_ascii_case("zip") || ext.eq_ignore_ascii_case("7z")
            })
        {
            return Err(ArchiveError::DataError("invalid archive header".into()));
        }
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
    extract_archive_path(
        &archive.path,
        destination,
        selected,
        overwrite,
        restore_metadata,
        options,
    )
}

/// Tests all compressed data in an archive.
pub fn test_archive(
    archive: &LoadedArchive,
    options: &ArchiveOptions,
) -> ArchiveResult<OperationReport> {
    test_archive_path(&archive.path, options)
}

/// Tests an archive by path without listing it first.
pub fn test_archive_path(
    path: impl Into<PathBuf>,
    options: &ArchiveOptions,
) -> ArchiveResult<OperationReport> {
    let path = resolve_split_archive_path(path.into());
    let engine = load_engine()?;
    let mut input = volumes::open(&path)?;
    let volumes = volume_provider(&path);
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
    let mut input = volumes::open(&path)?;
    let volumes = volume_provider(&path);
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
///
/// The returned report measures the final file size in bytes, excluding any
/// header rewrites. When requested, verification runs before publication.
/// Symbolic links inside directories are skipped and counted in the report.
/// A symbolic link selected directly is an error.
/// With `volume_size`, ZIP and 7z create numbered parts starting at `.001`.
/// Existing parts are never replaced, even when replacing a single file is allowed.
pub fn create_archive(
    sources: Vec<PathBuf>,
    output: PathBuf,
    format: ArchiveFormatId,
    create: CreateOptions,
    test_after: bool,
    options: &ArchiveOptions,
) -> ArchiveResult<OperationReport> {
    if create.volume_size.is_some() {
        return create_new_archive(sources, output, format, create, test_after, options);
    }
    let (archive, report) = encode_archive(sources, output, format, create, test_after, options)?;
    archive.commit()?;
    Ok(report)
}

/// Creates an archive only if its output path is still free at publication.
///
/// This is the non-replacing counterpart of [`create_archive`] for automatic
/// operations that do not ask the user to confirm overwriting a file.
pub fn create_new_archive(
    sources: Vec<PathBuf>,
    output: PathBuf,
    format: ArchiveFormatId,
    create: CreateOptions,
    test_after: bool,
    options: &ArchiveOptions,
) -> ArchiveResult<OperationReport> {
    let mut create = create;
    let size = create.volume_size.take();
    if let Some(size) = size {
        volumes::validate(&output, format.as_str(), size)?;
    }
    let (archive, report) =
        encode_archive(sources, output.clone(), format, create, test_after, options)?;
    if let Some(size) = size {
        volumes::publish(archive, &output, size, &options.cancellation)?;
    } else {
        archive.commit_new()?;
    }
    Ok(report)
}

fn encode_archive(
    sources: Vec<PathBuf>,
    output: PathBuf,
    format: ArchiveFormatId,
    create: CreateOptions,
    test_after: bool,
    options: &ArchiveOptions,
) -> ArchiveResult<(AtomicFile, OperationReport)> {
    for source in &sources {
        validate_output_path(source, &output)?;
    }
    let engine = load_engine()?;
    let mut source = FileSystemSource::from_paths(sources)?;
    let mut archive = AtomicFile::create(&output)?;
    let mut context = options.context(Arc::new(NoVolumeProvider));
    let mut report = engine.create(&format, &mut source, &mut archive, &create, &context)?;
    report.symlinks_skipped = source.symlinks_skipped();
    match report.symlinks_skipped {
        0 => {}
        1 => report.warnings.push("skipped 1 symbolic link".to_owned()),
        count => report
            .warnings
            .push(format!("skipped {count} symbolic links")),
    }
    // Seekable formats can write the same header twice. Count it only once.
    report.bytes_written = std::io::Seek::seek(&mut archive, std::io::SeekFrom::End(0))?;
    if test_after {
        if let Some(password) = create.password {
            context = context.with_password_provider(Arc::new(StaticPassword(password)));
        }
        engine.test_format(
            &format,
            archive.verification_reader()?,
            &TestOptions::default(),
            &context,
        )?;
    }
    context.check_cancelled()?;
    Ok((archive, report))
}

/// Detects the archive format from content and filename.
pub fn detect_archive(
    path: impl AsRef<Path>,
    options: &ArchiveOptions,
) -> ArchiveResult<format7z::DetectionResult> {
    let path = resolve_split_archive_path(path);
    let mut archive = volumes::open(&path)?;
    let hint = format7z::sniff_prefix(&mut archive, Some(&path.to_string_lossy()))?;
    let context = options.context(volume_provider(&path));
    load_engine()?.detect(&mut archive, Some(&hint), &context)
}

/// Returns the destination selected by smart extraction.
pub fn smart_destination(
    archive: &LoadedArchive,
    base: &Path,
    policy: CollisionPolicy,
) -> ArchiveResult<PathBuf> {
    let existing = existing_names(base)?;
    let name = smart_destination_name(
        &archive_stem(&archive.path),
        &archive.entries,
        &existing,
        policy,
    )?;
    if name.is_empty() {
        Ok(base.to_owned())
    } else {
        Ok(base.join(name))
    }
}

/// Where extracted entries will be written.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExtractLayout {
    /// Folder passed to the extraction sink.
    pub destination: PathBuf,
    /// Folder that receives the archive's visible root.
    pub root: PathBuf,
}

/// Resolves the extraction base and the folder that actually receives the files.
///
/// Smart extraction may add an archive-name folder. A single top-level
/// directory is preserved, and `rename` appends `_1`, `_2`, ... when that
/// directory already exists.
pub fn plan_extract_layout(
    archive: &LoadedArchive,
    selected: &BTreeSet<String>,
    base: &Path,
    smart: bool,
    rename: bool,
) -> ArchiveResult<ExtractLayout> {
    let base = base.to_owned();
    let included = archive
        .entries
        .iter()
        .filter(|entry| selection_includes(entry.name.as_str(), selected))
        .collect::<Vec<_>>();
    if included.is_empty() {
        return Ok(ExtractLayout {
            destination: base.clone(),
            root: base,
        });
    }
    let single_directory = single_top_level_directory(&included);
    if smart {
        if let Some(top_level) = &single_directory {
            let root = unique_root(base.join(top_level), rename);
            return Ok(ExtractLayout {
                destination: base,
                root,
            });
        }
        let existing = existing_names(&base)?;
        let owned: Vec<ArchiveEntry>;
        let entries: &[ArchiveEntry] = if selected.is_empty() {
            &archive.entries
        } else {
            owned = included.iter().map(|entry| (**entry).clone()).collect();
            &owned
        };
        let name = smart_destination_name(
            &archive_stem(&archive.path),
            entries,
            &existing,
            CollisionPolicy::AutoRename,
        )?;
        if name.is_empty() {
            return Ok(ExtractLayout {
                destination: base.clone(),
                root: base,
            });
        }
        let root = base.join(name);
        return Ok(ExtractLayout {
            destination: root.clone(),
            root,
        });
    }
    if let Some(top_level) = single_directory {
        let root = unique_root(base.join(top_level), rename);
        return Ok(ExtractLayout {
            destination: base,
            root,
        });
    }
    Ok(ExtractLayout {
        destination: base.clone(),
        root: base,
    })
}

fn selection_includes(name: &str, selected: &BTreeSet<String>) -> bool {
    selected.is_empty()
        || selected.iter().any(|selected| {
            same_or_descendant(name, selected) || same_or_descendant(selected, name)
        })
}

fn single_top_level_directory(entries: &[&ArchiveEntry]) -> Option<String> {
    let mut top_level: Option<&str> = None;
    let mut has_directory = false;
    for entry in entries {
        let first = entry.name.as_str().split('/').next()?;
        match top_level {
            Some(existing) if existing != first => return None,
            Some(_) => {}
            None => top_level = Some(first),
        }
        if entry.kind == EntryKind::Directory || entry.name.as_str().contains('/') {
            has_directory = true;
        }
    }
    has_directory
        .then(|| top_level.map(str::to_owned))
        .flatten()
}

fn unique_root(candidate: PathBuf, rename: bool) -> PathBuf {
    if !rename || fs::symlink_metadata(&candidate).is_err() {
        return candidate;
    }
    let parent = candidate.parent().unwrap_or_else(|| Path::new("."));
    let name = candidate
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| String::from("archive"));
    for index in 1..10_000 {
        let next = parent.join(format!("{name}_{index}"));
        if fs::symlink_metadata(&next).is_err() {
            return next;
        }
    }
    candidate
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
            capabilities: descriptor.capabilities.clone(),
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

pub(crate) fn load_engine() -> ArchiveResult<ArchiveEngine> {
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

/// Provides a known password without requiring a prompt callback.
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
        selection_includes(name, &self.selected)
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

/// Archive name without the volume number and final extension, safe as one component.
#[must_use]
pub fn archive_stem(path: &Path) -> String {
    let base = volumes::base_path(path);
    base.as_deref()
        .unwrap_or(path)
        .file_stem()
        .and_then(|name| name.to_str())
        .filter(|name| !matches!(*name, "" | "." | ".."))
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
    use std::collections::{BTreeMap, BTreeSet};
    use std::fs;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::{
        ArchiveOptions, LoadedArchive, build_folder_map, create_archive, extract_archive,
        load_archive, plan_extract_layout, same_or_descendant,
    };
    use crate::OverwritePolicy;
    use format7z::{ArchiveEntry, ArchiveFormatId, CreateOptions, EntryId, EntryKind, EntryName};

    fn temp_root(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos();
        std::env::temp_dir().join(format!("x-layout-{label}-{}-{nanos}", std::process::id()))
    }

    fn archive(path: PathBuf, entries: Vec<ArchiveEntry>) -> LoadedArchive {
        LoadedArchive {
            path,
            entries,
            folders: BTreeMap::new(),
        }
    }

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

    #[test]
    fn single_top_level_folder_renames_only_when_requested() {
        let root = temp_root("single");
        let base = root.join("out");
        fs::create_dir_all(base.join("xxx")).expect("existing root");
        let archive = archive(
            root.join("archive.7z"),
            vec![
                ArchiveEntry::new(
                    EntryId::new(1),
                    EntryName::new("xxx").expect("directory name"),
                    EntryKind::Directory,
                ),
                ArchiveEntry::file(
                    EntryId::new(2),
                    EntryName::new("xxx/a.txt").expect("file name"),
                    Some(1),
                ),
            ],
        );

        let layout =
            plan_extract_layout(&archive, &BTreeSet::new(), &base, true, true).expect("layout");
        assert_eq!(layout.destination, base);
        assert_eq!(layout.root, base.join("xxx_1"));

        let layout =
            plan_extract_layout(&archive, &BTreeSet::new(), &base, true, false).expect("layout");
        assert_eq!(layout.root, base.join("xxx"));

        fs::remove_dir_all(root).expect("cleanup");
    }

    #[test]
    fn smart_multiple_roots_use_a_numbered_archive_folder() {
        let root = temp_root("multiple");
        let base = root.join("out");
        fs::create_dir_all(base.join("archive")).expect("existing folder");
        fs::create_dir_all(base.join("archive_1")).expect("second existing folder");
        let archive = archive(
            root.join("archive.7z"),
            vec![
                ArchiveEntry::file(
                    EntryId::new(1),
                    EntryName::new("a.txt").expect("file name"),
                    Some(1),
                ),
                ArchiveEntry::file(
                    EntryId::new(2),
                    EntryName::new("b.txt").expect("file name"),
                    Some(1),
                ),
            ],
        );

        let layout =
            plan_extract_layout(&archive, &BTreeSet::new(), &base, true, false).expect("layout");
        assert_eq!(layout.destination, base.join("archive_2"));
        assert_eq!(layout.root, base.join("archive_2"));

        fs::remove_dir_all(root).expect("cleanup");
    }

    #[test]
    fn selected_extraction_skips_other_entries_without_finishing_them() {
        for format in ["zip", "7z"] {
            let root = temp_root(&format!("selected-extract-{format}"));
            fs::create_dir_all(&root).expect("test root");
            let first = root.join("a.txt");
            let folder = root.join("docs");
            fs::create_dir_all(&folder).expect("docs folder");
            let second = folder.join("b.txt");
            fs::write(&first, b"a").expect("first source");
            fs::write(&second, b"b").expect("second source");
            let archive_path = root.join(format!("sample.{format}"));
            let options = ArchiveOptions::default();
            create_archive(
                vec![first, folder],
                archive_path.clone(),
                ArchiveFormatId::new(format),
                CreateOptions::default(),
                false,
                &options,
            )
            .expect("archive should be created");
            let archive = load_archive(archive_path, &options).expect("archive should load");
            let destination = root.join("out");
            let selected = BTreeSet::from([String::from("docs/b.txt")]);
            extract_archive(
                &archive,
                destination.clone(),
                selected,
                OverwritePolicy::Rename,
                false,
                &options,
            )
            .expect("selected extraction should finish");

            assert_eq!(
                fs::read(destination.join("docs/b.txt")).expect("selected file"),
                b"b"
            );
            assert!(!destination.join("a.txt").exists());
            fs::remove_dir_all(root).expect("cleanup");
        }
    }

    #[test]
    fn layout_follows_the_selected_entries() {
        let root = temp_root("selected");
        fs::create_dir_all(&root).expect("test root");
        let base = root.join("out");
        let archive = archive(
            root.join("archive.7z"),
            vec![
                ArchiveEntry::file(
                    EntryId::new(1),
                    EntryName::new("foo/a.txt").expect("file name"),
                    Some(1),
                ),
                ArchiveEntry::file(
                    EntryId::new(2),
                    EntryName::new("bar/b.txt").expect("file name"),
                    Some(1),
                ),
            ],
        );
        let selected = BTreeSet::from([String::from("foo/a.txt")]);

        let layout = plan_extract_layout(&archive, &selected, &base, true, true).expect("layout");
        assert_eq!(layout.destination, base);
        assert_eq!(layout.root, base.join("foo"));

        fs::remove_dir_all(root).expect("cleanup");
    }

    #[test]
    fn simple_api_infers_formats_and_preserves_conflicts() {
        for format in ["zip", "7z"] {
            let root = temp_root(format);
            let input = root.join("work");
            fs::create_dir_all(&input).unwrap();
            fs::write(input.join("资料.txt"), "hello").unwrap();
            let archive = root.join(format!("backup.{format}"));
            let report = crate::pack([&input], &archive).unwrap();
            let original = fs::read(&archive).unwrap();
            assert_eq!(report.bytes_written, original.len() as u64);
            assert!(crate::pack([&input], &archive).is_err());
            assert_eq!(fs::read(&archive).unwrap(), original);
            let extracted = crate::extract(&archive, &root).unwrap();
            assert_eq!(extracted, root.join("work_1"));
            assert_eq!(
                fs::read_to_string(extracted.join("资料.txt")).unwrap(),
                "hello"
            );
            fs::remove_dir_all(root).unwrap();
        }
    }

    #[cfg(unix)]
    #[test]
    fn directory_creation_skips_symlinks_without_reading_their_targets() {
        use std::os::unix::fs::symlink;

        let root = temp_root("source-links");
        let source = root.join("slides");
        let folder = source.join("资料");
        let external = root.join("outside");
        fs::create_dir_all(&folder).unwrap();
        fs::create_dir(&external).unwrap();
        fs::write(external.join("private"), b"external").unwrap();
        fs::write(folder.join("notes"), b"internal").unwrap();
        symlink(&external, folder.join("外部项目")).unwrap();
        symlink("notes", folder.join("copy")).unwrap();
        symlink("missing", folder.join("dangling")).unwrap();
        symlink("..", folder.join("cycle")).unwrap();

        for format in ["zip", "7z"] {
            let output = root.join(format!("slides.{format}"));
            let report = crate::pack([&source], &output).unwrap();
            assert_eq!(report.symlinks_skipped, 4);
            assert_eq!(report.warnings.len(), 1);
            let loaded = load_archive(output.clone(), &ArchiveOptions::default()).unwrap();
            let names: BTreeSet<_> = loaded.entries.iter().map(|e| e.name.as_str()).collect();
            assert_eq!(
                names,
                BTreeSet::from(["slides", "slides/资料", "slides/资料/notes"])
            );
            let restored = root.join(format);
            crate::extract(output, &restored).unwrap();
            assert_eq!(
                fs::read(restored.join("slides/资料/notes")).unwrap(),
                b"internal"
            );
        }
        assert_eq!(fs::read_link(folder.join("外部项目")).unwrap(), external);
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn an_explicit_symlink_is_rejected_before_publication() {
        let root = temp_root("selected-link");
        fs::create_dir_all(&root).unwrap();
        let link = root.join("link");
        std::os::unix::fs::symlink(&root, &link).unwrap();
        let output = root.join("link.zip");
        for selected in [link.clone(), link.join("")] {
            let error = crate::pack([selected], &output).unwrap_err();
            assert!(matches!(error, format7z::ArchiveError::PathViolation(_)));
        }
        assert!(!output.exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn cancellation_during_verification_does_not_publish_the_output() {
        use crate::{CancellationToken, OperationKind, ProgressEvent};
        use std::sync::Arc;

        for existing in [true, false] {
            let root = temp_root("verification");
            fs::create_dir_all(&root).unwrap();
            let input = root.join("file.txt");
            let output = root.join("file.zip");
            fs::write(&input, "new content").unwrap();
            if existing {
                fs::write(&output, "keep me").unwrap();
            }
            let token = CancellationToken::new();
            let cancel = token.clone();
            let options = ArchiveOptions::default()
                .with_cancellation(token.clone())
                .with_progress(Arc::new(move |event| {
                    if matches!(
                        event,
                        ProgressEvent::Started {
                            operation: OperationKind::Test,
                            ..
                        }
                    ) {
                        cancel.cancel();
                    }
                }));
            let result = create_archive(
                vec![input],
                output.clone(),
                ArchiveFormatId::new("zip"),
                CreateOptions::default(),
                true,
                &options,
            );
            assert!(token.is_cancelled());
            assert!(result.is_err());
            assert_eq!(output.exists(), existing);
            if existing {
                assert_eq!(fs::read(&output).unwrap(), b"keep me");
            }
            assert_eq!(
                fs::read_dir(&root).unwrap().count(),
                1 + usize::from(existing)
            );
            fs::remove_dir_all(root).unwrap();
        }
    }

    #[test]
    fn encrypted_archives_accept_a_known_password_without_a_prompt() {
        use crate::{Password, test_archive_path};
        for format in ["zip", "7z"] {
            let root = temp_root("known-password");
            fs::create_dir_all(&root).unwrap();
            let file = root.join("report.txt");
            let output = root.join(format!("backup.{format}"));
            fs::write(&file, "sample").unwrap();
            let create = CreateOptions {
                header_encryption: format == "7z",
                password: Some(Password::new("example")),
                ..CreateOptions::default()
            };
            create_archive(
                vec![file],
                output.clone(),
                ArchiveFormatId::new(format),
                create,
                true,
                &ArchiveOptions::default(),
            )
            .unwrap();
            let options = ArchiveOptions::default().with_password(Password::new("example"));
            test_archive_path(&output, &options).unwrap();
            let destination = root.join("out");
            crate::extract_with_options(
                &output,
                &destination,
                true,
                OverwritePolicy::Rename,
                &options,
            )
            .unwrap();
            assert_eq!(fs::read(destination.join("report.txt")).unwrap(), b"sample");
            fs::remove_dir_all(root).unwrap();
        }
    }
}
