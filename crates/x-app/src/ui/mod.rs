//! The CPUI desktop workspace.

mod archive;
mod browser;
mod dialogs;
#[cfg(test)]
mod flow_tests;
mod format;
mod i18n;
mod job;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use cpui::{App, FileDialog, Key, Options, Shortcut, Theme, Ui, Waker, t};
use x_archive::{ArchiveError, ArchiveResult, CreateOptions, EntryKind, OperationKind};

use dialogs::{CompressDialog, DialogState, ExtractDialog};
use job::{JobEvent, JobOutput, PendingPassword, RunningJob};

use crate::settings::{OverwriteSetting, SettingsFile, load_user_settings, save_settings_atomic};
use crate::{integration, logging};

/// Maximum number of archives kept in the recent list.
const RECENT_LIMIT: usize = 8;

/// The application state.
pub struct XApp {
    pub(super) settings: SettingsFile,
    settings_path: Option<PathBuf>,
    pub(super) formats: Vec<archive::FormatOption>,
    pub(super) archive: Option<archive::LoadedArchive>,
    pub(super) prefix: String,
    pub(super) selected: BTreeSet<String>,
    pub(super) expanded: BTreeSet<String>,
    pub(super) tree_selected: Option<String>,
    pub(super) sort: Option<cpui::Sort>,
    pub(super) filter: String,
    pub(super) job: Option<RunningJob>,
    pub(super) pending_password: Option<PendingPassword>,
    pub(super) extract_dialog: Option<ExtractDialog>,
    pub(super) compress_dialog: Option<CompressDialog>,
    pub(super) dialogs: DialogState,
    pub(super) settings_open: bool,
    pub(super) about_open: bool,
    pub(super) confirm_quit: bool,
    quit_confirmed: bool,
    pub(super) status: String,
    pub(super) status_is_error: bool,
    waker: Option<Waker>,
    initial_archive: Option<PathBuf>,
    started: bool,
    toast: Option<(String, bool)>,
    focus_filter: bool,
    filter_focused: bool,
    last_window_size: (u32, u32),
    pending_maximize: bool,
    loading_path: Option<PathBuf>,
}

impl XApp {
    fn new(
        settings: SettingsFile,
        settings_path: Option<PathBuf>,
        initial_archive: Option<PathBuf>,
    ) -> Self {
        let (formats, status, status_is_error) = match archive::creation_formats() {
            Ok(formats) => (formats, t!("status-ready").to_string(), false),
            Err(error) => (
                Vec::new(),
                t!("status-failed", message = error.to_string()).to_string(),
                true,
            ),
        };
        let window_size = settings.ui.window_size();
        let window_maximized = settings.ui.window_maximized;
        logging::info(format_args!(
            "desktop start: settings={:?}, formats={}, window={}x{}",
            settings_path,
            formats.len(),
            window_size.0,
            window_size.1
        ));
        Self {
            settings,
            settings_path,
            formats,
            archive: None,
            prefix: String::new(),
            selected: BTreeSet::new(),
            expanded: BTreeSet::new(),
            tree_selected: Some(String::new()),
            sort: None,
            filter: String::new(),
            job: None,
            pending_password: None,
            extract_dialog: None,
            compress_dialog: None,
            dialogs: DialogState::default(),
            settings_open: false,
            about_open: false,
            confirm_quit: false,
            quit_confirmed: false,
            status,
            status_is_error,
            waker: None,
            initial_archive,
            started: false,
            toast: None,
            focus_filter: false,
            filter_focused: false,
            last_window_size: window_size,
            pending_maximize: window_maximized,
            loading_path: None,
        }
    }

    fn waker(&mut self, ui: &Ui<'_>) -> Waker {
        self.waker.get_or_insert_with(|| ui.waker()).clone()
    }

    fn is_busy(&self) -> bool {
        self.job.is_some()
    }

    fn set_error(&mut self, message: String) {
        logging::error(format_args!("{message}"));
        self.status = message;
        self.status_is_error = true;
        self.toast = Some((self.status.clone(), true));
    }

    fn set_status(&mut self, message: String) {
        self.status = message;
        self.status_is_error = false;
    }

    fn persist_settings(&mut self) -> Result<(), String> {
        self.settings.ui.window_width = self.last_window_size.0;
        self.settings.ui.window_height = self.last_window_size.1;
        let Some(path) = &self.settings_path else {
            return Ok(());
        };
        save_settings_atomic(path, &self.settings).map_err(|error| error.to_string())
    }

    fn record_recent(&mut self, path: &Path) {
        let path = path.canonicalize().unwrap_or_else(|_| path.to_owned());
        let value = path.display().to_string();
        self.settings
            .ui
            .recent_archives
            .retain(|entry| entry != &value);
        self.settings.ui.recent_archives.insert(0, value);
        self.settings.ui.recent_archives.truncate(RECENT_LIMIT);
        let _ = self.persist_settings();
    }

    fn forget_recent(&mut self, path: &Path) {
        let path = path.canonicalize().unwrap_or_else(|_| path.to_owned());
        let value = path.display().to_string();
        let before = self.settings.ui.recent_archives.len();
        self.settings
            .ui
            .recent_archives
            .retain(|entry| entry != &value);
        if self.settings.ui.recent_archives.len() != before {
            let _ = self.persist_settings();
        }
    }

    fn clear_recent(&mut self) {
        if !self.settings.ui.recent_archives.is_empty() {
            self.settings.ui.recent_archives.clear();
            let _ = self.persist_settings();
            self.toast = Some((t!("status-recent-cleared").to_string(), false));
        }
    }

    fn save_geometry(&mut self) {
        let _ = self.persist_settings();
    }

    fn open_selected(&mut self, ui: &mut Ui<'_>) {
        let Some(name) = self.selected.iter().next().cloned() else {
            return;
        };
        if self.selected.len() != 1 {
            return;
        }
        self.open_entry(ui, name);
    }

    fn open_entry(&mut self, ui: &mut Ui<'_>, name: String) {
        if self.is_busy() {
            return;
        }
        let Some(archive) = self.archive.as_ref() else {
            return;
        };
        let entry = archive
            .entries
            .iter()
            .find(|entry| entry.name.as_str() == name);
        if entry.is_some_and(|entry| entry.kind == EntryKind::Directory)
            || (entry.is_none() && archive.folders.contains_key(&name))
        {
            self.navigate_to(name);
            return;
        }
        let Some(entry) = entry else {
            return;
        };
        if entry.kind != EntryKind::File {
            self.set_error(t!("error-open-entry", name = name).to_string());
            return;
        }
        logging::info(format_args!(
            "preview entry {name} from {}",
            archive.path.display()
        ));
        let preview = integration::preview_directory(&archive.path);
        let target = preview.join(&name);
        let archive = archive.clone();
        self.start_extract_request(
            ui,
            archive,
            preview,
            std::iter::once(name.clone()).collect(),
            false,
            OverwriteSetting::Replace,
            false,
            Some(target),
            false,
        );
        self.set_status(t!("status-opening-entry", name = name).to_string());
    }

    fn open_archive_location(&mut self) {
        let Some(archive) = self.archive.as_ref() else {
            return;
        };
        logging::info(format_args!(
            "open archive location {}",
            archive.path.display()
        ));
        match integration::open_containing_folder(&archive.path) {
            Ok(()) => {
                self.set_status(t!("status-opening-location").to_string());
            }
            Err(error) => {
                self.set_error(t!("error-open-location", message = error.to_string()).to_string());
            }
        }
    }

    fn copy_names(&mut self, ui: &mut Ui<'_>) {
        if self.selected.is_empty() {
            return;
        }
        let names = self.selected.iter().cloned().collect::<Vec<_>>().join("\n");
        ui.copy_text(names);
        self.toast = Some((t!("status-copied").to_string(), false));
    }

    fn reload_archive(&mut self, ui: &mut Ui<'_>) {
        if let Some(path) = self.archive.as_ref().map(|archive| archive.path.clone()) {
            self.start_load(path, ui);
        }
    }

    fn format_extension(&self) -> String {
        self.formats
            .iter()
            .find(|format| {
                format
                    .id
                    .as_str()
                    .eq_ignore_ascii_case(&self.settings.archive.default_format)
            })
            .or_else(|| self.formats.first())
            .map_or_else(|| String::from("zip"), |format| format.extension.clone())
    }

    fn open_archive_dialog(&mut self, ui: &mut Ui<'_>) {
        if self.is_busy() {
            return;
        }
        let mut extensions = self
            .formats
            .iter()
            .map(|format| format.extension.as_str())
            .collect::<Vec<_>>();
        extensions.extend([
            "zip", "7z", "rar", "tar", "gz", "bz2", "xz", "zst", "cab", "iso",
        ]);
        extensions.sort_unstable();
        extensions.dedup();
        let mut dialog = FileDialog::open_file()
            .title(t!("menu-open").to_string())
            .filter(t!("filter-archives").to_string(), &extensions);
        let directory = self
            .archive
            .as_ref()
            .and_then(|archive| archive.path.parent().map(Path::to_owned))
            .or_else(|| {
                self.settings
                    .ui
                    .recent_archives
                    .first()
                    .map(PathBuf::from)
                    .and_then(|path| path.parent().map(Path::to_owned))
            })
            .filter(|path| path.is_dir());
        if let Some(directory) = directory {
            dialog = dialog.directory(directory);
        }
        ui.show_file_dialog("open-archive", dialog);
    }

    fn open_compress_dialog(&mut self, _ui: &mut Ui<'_>, sources: Vec<PathBuf>) {
        if self.is_busy() {
            return;
        }
        if self.formats.is_empty() {
            self.set_error(t!("error-no-format").to_string());
            return;
        }
        let extension = self.format_extension();
        let output = if sources.is_empty() {
            dialogs::default_archive_name(&extension)
        } else {
            dialogs::default_output(&sources, &extension)
        };
        self.compress_dialog = Some(CompressDialog::new(
            &self.settings,
            &self.formats,
            sources,
            output,
        ));
        self.dialogs.compress_open = false;
    }

    fn open_extract_dialog(&mut self, _ui: &mut Ui<'_>) {
        if self.is_busy() {
            return;
        }
        let Some(archive) = self.archive.as_ref() else {
            self.set_error(t!("extract-no-archive").to_string());
            return;
        };
        let destination = archive
            .path
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .map_or_else(|| String::from("."), |path| path.display().to_string());
        self.extract_dialog = Some(ExtractDialog::new(
            &self.settings,
            self.selected.clone(),
            destination,
        ));
        self.dialogs.extract_open = false;
    }

    fn quick_extract(&mut self, ui: &mut Ui<'_>, smart: bool) {
        if self.is_busy() {
            return;
        }
        let Some(archive) = self.archive.clone() else {
            self.set_error(t!("extract-no-archive").to_string());
            return;
        };
        let destination = archive
            .path
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .map_or_else(|| PathBuf::from("."), Path::to_owned);
        self.start_extract_request(
            ui,
            archive,
            destination,
            self.selected.clone(),
            smart,
            self.settings.extraction.overwrite,
            self.settings.extraction.restore_metadata,
            None,
            false,
        );
    }

    fn quick_extract_named(&mut self, ui: &mut Ui<'_>) {
        if self.is_busy() {
            return;
        }
        let Some(archive) = self.archive.clone() else {
            self.set_error(t!("extract-no-archive").to_string());
            return;
        };
        let parent = archive
            .path
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .map_or_else(|| PathBuf::from("."), Path::to_owned);
        let stem = archive
            .path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .filter(|stem| !stem.is_empty())
            .unwrap_or("archive");
        let mut destination = parent.join(stem);
        if destination.exists() {
            for index in 2..10_000 {
                let candidate = parent.join(format!("{stem} ({index})"));
                if !candidate.exists() {
                    destination = candidate;
                    break;
                }
            }
        }
        logging::info(format_args!(
            "extract archive {} to named folder {}",
            archive.path.display(),
            destination.display()
        ));
        self.start_extract_request(
            ui,
            archive,
            destination,
            self.selected.clone(),
            false,
            self.settings.extraction.overwrite,
            self.settings.extraction.restore_metadata,
            None,
            false,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn start_extract_request(
        &mut self,
        ui: &mut Ui<'_>,
        archive: archive::LoadedArchive,
        destination: PathBuf,
        selected: BTreeSet<String>,
        smart: bool,
        overwrite: OverwriteSetting,
        restore_metadata: bool,
        open_after: Option<PathBuf>,
        delete_after: bool,
    ) {
        if self.is_busy() {
            return;
        }
        logging::info(format_args!(
            "gui extract {} to {} (smart={smart}, selected={}, overwrite={overwrite:?}, metadata={restore_metadata})",
            archive.path.display(),
            destination.display(),
            selected.len()
        ));
        let destination = if smart {
            match archive::smart_destination(
                &archive,
                &destination,
                x_archive::CollisionPolicy::AutoRename,
            ) {
                Ok(destination) => destination,
                Err(error) => {
                    self.set_error(error.to_string());
                    return;
                }
            }
        } else {
            destination
        };
        let settings = self.settings.clone();
        let source = archive.path.clone();
        let delete_source = delete_after.then_some(source);
        let overwrite = overwrite_policy(overwrite);
        let waker = self.waker(ui);
        let job = RunningJob::start(
            OperationKind::Extract,
            waker,
            move |progress, cancellation, password| {
                let options = archive::options(&settings, progress, cancellation, password);
                archive::extract_archive(
                    &archive,
                    destination,
                    selected,
                    overwrite,
                    restore_metadata,
                    &options,
                )
                .map(JobOutput::Report)
                .map_err(|error| error.to_string())
            },
        );
        self.job = Some(job);
        if let Some(job) = self.job.as_mut() {
            job.open_after = open_after;
            job.delete_source = delete_source;
        }
        self.set_status(t!("progress-extracting").to_string());
    }

    fn start_create_request(
        &mut self,
        ui: &mut Ui<'_>,
        sources: Vec<PathBuf>,
        output: PathBuf,
        format: x_archive::ArchiveFormatId,
        options: CreateOptions,
        test_after: bool,
    ) {
        if self.is_busy() {
            return;
        }
        logging::info(format_args!(
            "gui create {} as {} from {} source(s) (test={test_after})",
            output.display(),
            format,
            sources.len()
        ));
        let settings = self.settings.clone();
        let waker = self.waker(ui);
        let job = RunningJob::start(
            OperationKind::Create,
            waker,
            move |progress, cancellation, _password| {
                let archive_options = archive::create_options(&settings, progress, cancellation);
                archive::create_archive(
                    sources,
                    output,
                    format,
                    options,
                    test_after,
                    &archive_options,
                )
                .map(JobOutput::Report)
                .map_err(|error| error.to_string())
            },
        );
        self.job = Some(job);
        self.set_status(t!("progress-creating").to_string());
    }

    fn start_test(&mut self, ui: &mut Ui<'_>) {
        if self.is_busy() {
            return;
        }
        let Some(archive) = self.archive.clone() else {
            return;
        };
        logging::info(format_args!("gui test archive {}", archive.path.display()));
        let settings = self.settings.clone();
        let waker = self.waker(ui);
        let job = RunningJob::start(
            OperationKind::Test,
            waker,
            move |progress, cancellation, password| {
                let options = archive::options(&settings, progress, cancellation, password);
                archive::test_archive(&archive, &options)
                    .map(JobOutput::Report)
                    .map_err(|error| error.to_string())
            },
        );
        self.job = Some(job);
        self.set_status(t!("progress-testing").to_string());
    }

    fn start_load(&mut self, path: PathBuf, ui: &mut Ui<'_>) {
        if self.is_busy() {
            return;
        }
        if path.is_dir() {
            self.open_compress_dialog(ui, vec![path]);
            return;
        }
        logging::info(format_args!("open archive {}", path.display()));
        let settings = self.settings.clone();
        let waker = self.waker(ui);
        self.loading_path = Some(path.clone());
        let job = RunningJob::start(
            OperationKind::List,
            waker,
            move |progress, cancellation, password| {
                let options = archive::options(&settings, progress, cancellation, password);
                archive::load_archive(path, &options)
                    .map(JobOutput::Archive)
                    .map_err(|error| error.to_string())
            },
        );
        self.job = Some(job);
        self.set_status(t!("progress-opening").to_string());
    }

    fn open_path(&mut self, path: PathBuf, ui: &mut Ui<'_>) {
        self.start_load(path, ui);
    }

    fn close_archive(&mut self) {
        if self.is_busy() {
            return;
        }
        self.archive = None;
        self.prefix.clear();
        self.filter.clear();
        self.selected.clear();
        self.expanded.clear();
        self.tree_selected = Some(String::new());
        self.status = t!("status-ready").to_string();
        self.status_is_error = false;
    }

    fn navigate_to(&mut self, prefix: String) {
        self.expand_ancestors(&prefix);
        self.prefix = prefix.clone();
        self.selected.clear();
        self.tree_selected = Some(prefix);
    }

    fn expand_ancestors(&mut self, prefix: &str) {
        let mut parent = String::new();
        for component in prefix.split('/').filter(|part| !part.is_empty()) {
            if !parent.is_empty() {
                parent.push('/');
            }
            parent.push_str(component);
            self.expanded.insert(parent.clone());
        }
    }

    fn select_all(&mut self, _ui: &mut Ui<'_>) {
        let Some(archive) = self.archive.as_ref() else {
            return;
        };
        let names = browser::visible_names(archive, &self.prefix, &self.filter);
        if names.is_empty() {
            return;
        }
        if names.iter().all(|name| self.selected.contains(name)) {
            self.selected.clear();
        } else {
            self.selected.extend(names);
        }
    }

    fn open_settings(&mut self, _ui: &mut Ui<'_>) {
        self.settings_open = true;
        self.dialogs.settings_open = false;
    }

    fn apply_settings(&mut self, ui: &mut Ui<'_>) {
        ui.set_appearance(i18n::appearance(self.settings.ui.theme));
        ui.set_locale(i18n::locale(self.settings.ui.language));
        let tag = i18n::tag(self.settings.ui.language);
        ui.set_language(tag);
        ui.set_title(t!("app-title").to_string());
    }

    fn save_settings(&mut self, _ui: &mut Ui<'_>) {
        match self.persist_settings() {
            Ok(()) => {
                logging::info(format_args!("settings saved"));
                self.set_status(t!("settings-saved").to_string());
            }
            Err(error) => {
                self.set_error(t!("error-settings", message = error).to_string());
            }
        }
    }

    fn poll_jobs(&mut self) {
        let mut prompt = None;
        let mut finished = None;
        if let Some(job) = self.job.as_mut() {
            while let Some(event) = job.poll() {
                match event {
                    JobEvent::Prompt(request) => {
                        prompt = Some(request);
                    }
                    JobEvent::Finished(result) => {
                        finished = Some(result);
                        break;
                    }
                }
            }
        }
        if let Some(prompt) = prompt
            && self.pending_password.is_none()
        {
            logging::info(format_args!(
                "password requested: reason={:?}, attempt={}",
                prompt.request.reason, prompt.request.attempt
            ));
            self.pending_password = Some(PendingPassword::new(prompt));
            self.dialogs.password_open = false;
        }
        if let Some(result) = finished {
            let Some(job) = self.job.take() else {
                return;
            };
            self.pending_password = None;
            let open_after = job.open_after.clone();
            let delete_source = job.delete_source.clone();
            let warnings = job.warning().map(str::to_owned);
            let cancelled = job.cancellation.is_cancelled();
            self.finish_job(
                job.kind,
                result,
                open_after,
                delete_source,
                warnings,
                cancelled,
            );
        }
    }

    fn finish_job(
        &mut self,
        kind: OperationKind,
        result: Result<JobOutput, String>,
        open_after: Option<PathBuf>,
        delete_source: Option<PathBuf>,
        warning: Option<String>,
        cancelled: bool,
    ) {
        match &result {
            Ok(JobOutput::Archive(archive)) => logging::info(format_args!(
                "archive opened {}: {} entries",
                archive.path.display(),
                archive.entries.len()
            )),
            Ok(JobOutput::Report(report)) => logging::info(format_args!(
                "{:?} completed: {} entries, {} bytes read, {} bytes written",
                kind, report.entries_completed, report.bytes_read, report.bytes_written
            )),
            Err(error) => logging::error(format_args!("{kind:?} failed: {error}")),
        }
        match result {
            Ok(JobOutput::Archive(archive)) => {
                let count = archive.entries.len();
                let path = archive.path.clone();
                self.prefix.clear();
                self.filter.clear();
                self.selected.clear();
                self.expanded.clear();
                self.expanded.insert(String::new());
                self.tree_selected = Some(String::new());
                self.archive = Some(archive);
                self.loading_path = None;
                self.record_recent(&path);
                self.status = format!(
                    "{} · {}",
                    t!("status-opened"),
                    t!("entries-summary", count = count)
                );
                self.status_is_error = false;
            }
            Ok(JobOutput::Report(report)) => {
                let completed = match kind {
                    OperationKind::Extract => t!("status-extracted"),
                    OperationKind::Create | OperationKind::Update => t!("status-created"),
                    OperationKind::Test => t!("status-tested"),
                    OperationKind::List | OperationKind::Detect => t!("status-opened"),
                };
                self.status = format!(
                    "{completed} · {}",
                    t!("entries-summary", count = report.entries_completed as usize)
                );
                self.status_is_error = false;
                self.toast = Some((self.status.clone(), false));
                if let Some(source) = delete_source {
                    match std::fs::remove_file(&source) {
                        Ok(()) => {
                            self.status = t!("status-deleted-source").to_string();
                        }
                        Err(error) => {
                            self.toast = Some((
                                t!("status-delete-source-failed", message = error.to_string())
                                    .to_string(),
                                true,
                            ));
                        }
                    }
                }
                if let Some(path) = open_after
                    && let Err(error) = integration::open_path(&path)
                {
                    self.toast = Some((
                        t!("error-open-location", message = error.to_string()).to_string(),
                        true,
                    ));
                }
            }
            Err(error) => {
                if kind == OperationKind::List
                    && let Some(path) = self.loading_path.take()
                    && !path.exists()
                {
                    self.forget_recent(&path);
                }
                if cancelled || error.to_ascii_lowercase().contains("cancel") {
                    self.status = t!("status-cancelled").to_string();
                    self.status_is_error = false;
                } else {
                    self.set_error(t!("status-failed", message = error).to_string());
                }
            }
        }
        if let Some(warning) = warning {
            self.toast = Some((warning, true));
        }
    }

    fn cancel_job(&mut self) {
        if let Some(pending) = self.pending_password.take() {
            pending.answer(None);
        }
        if let Some(job) = self.job.as_mut() {
            job.cancel();
            self.status = t!("status-cancelling").to_string();
            self.status_is_error = false;
        }
    }

    fn handle_dropped(&mut self, ui: &mut Ui<'_>) {
        let dropped = ui.dropped_files().to_vec();
        if dropped.is_empty() {
            return;
        }
        if self.is_busy() {
            self.toast = Some((t!("toast-busy").to_string(), true));
            return;
        }
        if let Some(dialog) = self.compress_dialog.as_mut() {
            dialogs::add_sources(dialog, dropped.into_iter());
            return;
        }
        if self.dialog_active() {
            return;
        }
        if dropped.len() == 1 {
            let path = dropped.into_iter().next().expect("one dropped path");
            if path.is_file() && self.looks_like_archive(&path) {
                self.start_load(path, ui);
            } else {
                self.open_compress_dialog(ui, vec![path]);
            }
            return;
        }
        if dropped
            .iter()
            .all(|path| path.is_file() && self.looks_like_archive(path))
        {
            let ignored = dropped.len() - 1;
            let first = dropped.into_iter().next().expect("one dropped path");
            self.start_load(first, ui);
            self.toast = Some((t!("toast-one-archive", count = ignored).to_string(), true));
            return;
        }
        self.open_compress_dialog(ui, dropped);
    }

    fn looks_like_archive(&self, path: &Path) -> bool {
        let Some(extension) = path.extension().and_then(|extension| extension.to_str()) else {
            return false;
        };
        let extension = extension.to_ascii_lowercase();
        self.formats
            .iter()
            .any(|format| format.extension.eq_ignore_ascii_case(&extension))
            || matches!(
                extension.as_str(),
                "zip"
                    | "7z"
                    | "rar"
                    | "tar"
                    | "gz"
                    | "bz2"
                    | "xz"
                    | "zst"
                    | "cab"
                    | "iso"
                    | "lzma"
                    | "z"
                    | "ar"
                    | "cpio"
                    | "deb"
                    | "rpm"
                    | "wim"
            )
    }

    fn handle_shortcuts(&mut self, ui: &mut Ui<'_>) {
        if self.dialog_active() || self.is_busy() {
            return;
        }
        if ui.shortcut_pressed(Shortcut::command('o').shift()) && self.archive.is_some() {
            self.open_archive_location();
        } else if ui.shortcut_pressed(Shortcut::command('c').shift()) && self.archive.is_some() {
            self.quick_extract(ui, false);
        } else if ui.shortcut_pressed(Shortcut::command('s').shift()) && self.archive.is_some() {
            self.quick_extract(ui, true);
        } else if ui.shortcut_pressed(Shortcut::command('t')) && self.archive.is_some() {
            self.start_test(ui);
        } else if ui.key_pressed(Key::F4) && self.archive.is_some() {
            self.close_archive();
        } else if ui.shortcut_pressed(Shortcut::command('f')) {
            self.focus_filter = true;
        } else if ui.key_pressed(Key::Backspace)
            && !self.filter_focused
            && self.archive.is_some()
            && !self.prefix.is_empty()
        {
            self.navigate_to(format::parent_prefix(&self.prefix));
        } else if ui.key_pressed(Key::F5) && self.archive.is_some() {
            self.reload_archive(ui);
        } else if ui.key_pressed(Key::Escape) {
            if self.filter.is_empty() {
                self.selected.clear();
            } else {
                self.filter.clear();
            }
        } else if ui.shortcut_pressed(Shortcut::command('o')) {
            self.open_archive_dialog(ui);
        } else if ui.shortcut_pressed(Shortcut::command('n')) {
            self.open_compress_dialog(ui, Vec::new());
        } else if ui.shortcut_pressed(Shortcut::command('e')) && self.archive.is_some() {
            self.open_extract_dialog(ui);
        } else if ui.shortcut_pressed(Shortcut::command('a')) && self.archive.is_some() {
            self.select_all(ui);
        } else if ui.shortcut_pressed(Shortcut::command(',')) {
            self.open_settings(ui);
        }
    }

    fn dialog_active(&self) -> bool {
        self.extract_dialog.is_some()
            || self.compress_dialog.is_some()
            || self.settings_open
            || self.about_open
            || self.pending_password.is_some()
            || self.confirm_quit
    }

    fn window_title(&self) -> String {
        let base = t!("app-title").to_string();
        self.archive.as_ref().map_or(base.clone(), |archive| {
            let name = archive.path.file_name().map_or_else(
                || archive.path.display().to_string(),
                |name| name.to_string_lossy().into_owned(),
            );
            format!("{name} — {base}")
        })
    }
}

impl App for XApp {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        self.waker.get_or_insert_with(|| ui.waker());
        let (width, height) = ui.window_size();
        let maximized = ui.window_maximized();
        self.settings.ui.window_maximized = maximized;
        if !maximized && width >= 400.0 && height >= 300.0 {
            self.last_window_size = (width.round() as u32, height.round() as u32);
        }
        self.poll_jobs();
        if !self.started {
            self.started = true;
            if let Some(path) = self.initial_archive.take() {
                self.start_load(path, ui);
            }
        }
        if std::mem::take(&mut self.pending_maximize) {
            ui.set_window_maximized(true);
        }
        self.handle_file_dialogs(ui);
        self.handle_dropped(ui);
        self.handle_shortcuts(ui);
        ui.set_title(self.window_title());
        self.ui_browser(ui);
        if let Some((message, error)) = self.toast.take() {
            let toast = ui.toast(message);
            if error {
                toast.danger();
            } else {
                toast.success();
            }
        }
        self.ui_progress(ui);
        self.ui_extract_dialog(ui);
        self.ui_compress_dialog(ui);
        self.ui_settings_dialog(ui);
        self.ui_about_dialog(ui);
        self.ui_password_dialog(ui);
        self.ui_quit_dialog(ui);
    }

    fn update(&mut self, app: &mut cpui::AppControl<'_>) {
        self.poll_jobs();
        if app.windows().is_empty() {
            app.quit();
        }
    }

    fn close_requested(&mut self, _window: cpui::Window) -> bool {
        self.save_geometry();
        if self.job.is_some() && !self.quit_confirmed {
            self.confirm_quit = true;
            self.dialogs.quit_open = false;
            return false;
        }
        self.cancel_job();
        true
    }
}

fn overwrite_policy(setting: OverwriteSetting) -> x_archive::OverwritePolicy {
    match setting {
        OverwriteSetting::Error => x_archive::OverwritePolicy::Error,
        OverwriteSetting::Replace => x_archive::OverwritePolicy::Replace,
        OverwriteSetting::Skip => x_archive::OverwritePolicy::Skip,
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{RECENT_LIMIT, XApp};
    use crate::settings::SettingsFile;

    #[test]
    fn recent_archives_move_to_the_front_and_stay_bounded() {
        let mut app = XApp::new(SettingsFile::default(), None, None);
        for index in 0..RECENT_LIMIT + 3 {
            app.record_recent(Path::new(&format!("/tmp/x-recent-{index}.7z")));
        }
        assert_eq!(app.settings.ui.recent_archives.len(), RECENT_LIMIT);
        assert_eq!(
            app.settings.ui.recent_archives.first().map(String::as_str),
            Some("/tmp/x-recent-10.7z")
        );
        app.record_recent(Path::new("/tmp/x-recent-5.7z"));
        assert_eq!(
            app.settings.ui.recent_archives.first().map(String::as_str),
            Some("/tmp/x-recent-5.7z")
        );
        assert_eq!(
            app.settings
                .ui
                .recent_archives
                .iter()
                .filter(|entry| entry.as_str() == "/tmp/x-recent-5.7z")
                .count(),
            1
        );
    }

    #[test]
    fn clearing_recent_archives_empties_the_list() {
        let mut app = XApp::new(SettingsFile::default(), None, None);
        app.record_recent(Path::new("/tmp/x-recent.7z"));
        app.clear_recent();
        assert!(app.settings.ui.recent_archives.is_empty());
    }
}

#[cfg(test)]
mod visual_tests {
    use std::io::Write;
    use std::sync::Arc;

    use x_archive::{CancellationToken, NoPasswordProvider};

    use super::archive::{self, ProgressSink};
    use super::{XApp, i18n};
    use crate::settings::{LanguagePreference, SettingsFile, ThemePreference};

    /// Renders the browser offscreen for manual visual inspection.
    #[test]
    #[ignore = "writes a snapshot file for manual inspection"]
    fn snapshot_browser() {
        let path = std::env::var_os("X_SNAPSHOT_ARCHIVE")
            .map(std::path::PathBuf::from)
            .expect("set X_SNAPSHOT_ARCHIVE to an archive path");
        let language = if std::env::var("X_SNAPSHOT_LANG").as_deref() == Ok("zh") {
            LanguagePreference::ZhCn
        } else {
            LanguagePreference::English
        };
        i18n::install(language);
        let mut settings = SettingsFile::default();
        settings.ui.language = language;
        settings.ui.theme = ThemePreference::Light;
        settings.ui.show_archive_path = false;
        if let Ok(recents) = std::env::var("X_SNAPSHOT_RECENTS") {
            settings.ui.recent_archives = recents
                .split(':')
                .filter(|path| !path.is_empty())
                .map(str::to_owned)
                .collect();
        }
        let progress: ProgressSink = Arc::new(x_archive::NoopProgressReporter);
        let options = archive::options(
            &settings,
            progress,
            CancellationToken::new(),
            Arc::new(NoPasswordProvider),
        );
        let loaded = archive::load_archive(path, &options).expect("archive should load");
        let mut app = XApp::new(settings, None, None);
        app.archive = Some(loaded);
        app.expanded.insert(String::new());
        app.started = true;
        if let Ok(prefix) = std::env::var("X_SNAPSHOT_PREFIX") {
            app.navigate_to(prefix);
        }
        match std::env::var("X_SNAPSHOT_DIALOG").as_deref() {
            Ok("welcome") => {
                app.archive = None;
            }
            Ok("extract") => {
                app.extract_dialog = Some(super::dialogs::ExtractDialog::new(
                    &app.settings,
                    std::collections::BTreeSet::new(),
                    String::from("/tmp/opencode/x-test/out"),
                ));
            }
            Ok("compress") => {
                app.compress_dialog = Some(super::dialogs::CompressDialog::new(
                    &app.settings,
                    &app.formats,
                    vec![std::path::PathBuf::from("/tmp/opencode/x-test/src")],
                    String::from("/tmp/opencode/x-test/archive.zip"),
                ));
            }
            Ok("settings") => {
                app.settings_open = true;
            }
            _ => {}
        }
        let mut context = cpui::Context::new(cpui::Theme::light());
        let width = std::env::var("X_SNAPSHOT_WIDTH")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(1180.0);
        let height = std::env::var("X_SNAPSHOT_HEIGHT")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(760.0);
        let mut target = cpui::Offscreen::new(width, height, 1.0).expect("offscreen target");
        for _ in 0..3 {
            target.invalidate();
            context.frame(&mut target, &mut app);
        }
        let snapshot = target.snapshot();
        let output = std::env::var_os("X_SNAPSHOT_OUT")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::path::PathBuf::from("/tmp/opencode/x-snapshot.ppm"));
        let mut file = std::fs::File::create(output).expect("snapshot file");
        write!(file, "P6\n{} {}\n255\n", snapshot.width, snapshot.height).expect("header");
        for pixel in &snapshot.pixels {
            file.write_all(&[
                ((pixel >> 16) & 0xff) as u8,
                ((pixel >> 8) & 0xff) as u8,
                (pixel & 0xff) as u8,
            ])
            .expect("pixel");
        }
    }
}

/// Opens the desktop window, optionally loading an archive first.
pub fn run(archive: Option<PathBuf>) -> ArchiveResult<()> {
    let _ = logging::init();
    let (settings, settings_path) = load_user_settings();
    i18n::install(settings.ui.language);
    let (width, height) = settings.ui.window_size();
    let mut options = Options::new(t!("app-title").to_string())
        .size(width, height)
        .min_size(760, 480)
        .centered()
        .app_id("x")
        .decorations(false)
        .appearance(i18n::appearance(settings.ui.theme))
        .locale(i18n::locale(settings.ui.language))
        .themes(Theme::light(), Theme::dark());
    if let Some(icon) = integration::window_icon() {
        options = options.icon(icon);
    }
    let app = XApp::new(settings, settings_path, archive);
    cpui::run(options, app).map_err(|error| ArchiveError::backend("cpui", error.to_string()))
}
