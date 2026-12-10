//! Bandizip-style dialogs: extract, compress, progress, password, settings and about.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use cpui::{FileDialog, IconName, Place, Scrollbar, Style, Ui, t};
use x_archive::{CreateOptions, OperationKind, Password};

use super::XApp;
use super::archive::{ExtractLayout, FormatOption, LoadedArchive};
use super::format::{entry_icon, format_bytes, format_duration, format_speed};
use super::paths;
use crate::settings::{LanguagePreference, OverwriteSetting, SettingsFile, ThemePreference};
use crate::{integration, logging};

/// Settings captured when the extract dialog opens.
pub struct ExtractDialog {
    /// Destination folder as typed.
    pub destination: String,
    /// Archive-relative names selected when the dialog opened.
    pub selected: BTreeSet<String>,
    /// Choose a safe subfolder from the archive name.
    pub smart: bool,
    /// Existing-file behavior.
    pub overwrite: OverwriteSetting,
    /// Restore timestamps and permissions.
    pub restore_metadata: bool,
    /// Open the destination after success.
    pub open_after: bool,
    /// Delete the archive after success.
    pub delete_after: bool,
    /// Validation message.
    pub error: Option<String>,
}

impl ExtractDialog {
    /// Creates the dialog from persisted defaults.
    #[must_use]
    pub fn new(settings: &SettingsFile, selected: BTreeSet<String>, destination: String) -> Self {
        Self {
            destination,
            selected,
            smart: settings.extraction.smart,
            overwrite: settings.extraction.overwrite,
            restore_metadata: settings.extraction.restore_metadata,
            open_after: settings.extraction.open_after,
            delete_after: settings.extraction.delete_after,
            error: None,
        }
    }
}

/// Resolves the extraction base and the folder that will receive the files.
fn resolved_layout(
    archive: &LoadedArchive,
    selected: &BTreeSet<String>,
    destination: &str,
    smart: bool,
    overwrite: OverwriteSetting,
) -> Result<ExtractLayout, String> {
    let destination = paths::input(destination);
    if destination.exists() && !destination.is_dir() {
        return Err(t!("extract-destination-not-folder").to_string());
    }
    super::archive::plan_extract_layout(
        archive,
        selected,
        &destination,
        smart,
        overwrite == OverwriteSetting::Rename,
    )
    .map_err(|error| error.to_string())
}

/// Settings captured when the compress dialog opens.
pub struct CompressDialog {
    /// Files and folders to include.
    pub sources: Vec<PathBuf>,
    /// Cached total size of the sources.
    pub sources_size: u64,
    /// Folder used when there are no sources to name the archive after.
    pub fallback_directory: PathBuf,
    /// Output archive path.
    pub output: String,
    /// Whether `output` follows sources and format instead of user edits.
    pub output_is_auto: bool,
    /// Index into the writable formats.
    pub format_index: usize,
    /// Compression level from 0 to 9.
    pub level: u8,
    /// Index into the current format's methods, with 0 meaning the default.
    pub method_index: usize,
    /// Optional archive password.
    pub password: String,
    /// Encrypt file names when the format supports it.
    pub encrypt_headers: bool,
    /// Use solid compression.
    pub solid: bool,
    /// Test the archive after creation.
    pub test_after: bool,
    /// Validation message.
    pub error: Option<String>,
}

impl CompressDialog {
    /// Creates the dialog from persisted defaults and the available formats.
    #[must_use]
    pub fn new(
        settings: &SettingsFile,
        formats: &[FormatOption],
        sources: Vec<PathBuf>,
        fallback_directory: PathBuf,
    ) -> Self {
        let format_index = formats
            .iter()
            .position(|format| {
                format
                    .id
                    .as_str()
                    .eq_ignore_ascii_case(&settings.archive.default_format)
            })
            .unwrap_or(0);
        let method_index = formats
            .get(format_index)
            .and_then(|format| {
                settings
                    .archive
                    .compression_method
                    .as_ref()
                    .and_then(|method| {
                        format
                            .methods
                            .iter()
                            .position(|candidate| candidate == method)
                    })
            })
            .map_or(0, |index| index + 1);
        let sources = sources
            .into_iter()
            .map(|source| paths::absolute(&source))
            .collect::<Vec<_>>();
        let sources_size = sources.iter().map(|source| path_size(source)).sum();
        let extension = formats
            .get(format_index)
            .map_or("zip", |format| format.extension.as_str());
        let output = paths::unique_archive_path(
            paths::default_archive_path(&sources, extension, &fallback_directory),
            &sources,
        );
        Self {
            sources,
            sources_size,
            fallback_directory,
            output: output.display().to_string(),
            output_is_auto: true,
            format_index,
            level: settings.archive.compression_level,
            method_index,
            password: String::new(),
            encrypt_headers: false,
            solid: false,
            test_after: settings.archive.test_after_create,
            error: None,
        }
    }

    /// Recomputes an untouched output path after sources or format change.
    pub fn refresh_output(&mut self, formats: &[FormatOption]) {
        if !self.output_is_auto {
            return;
        }
        let extension = self
            .format(formats)
            .map_or("zip", |format| format.extension.as_str());
        let output = paths::unique_archive_path(
            paths::default_archive_path(&self.sources, extension, &self.fallback_directory),
            &self.sources,
        );
        self.output = output.display().to_string();
    }

    /// Adds files or folders and updates an automatic output path.
    pub fn add_sources(
        &mut self,
        formats: &[FormatOption],
        candidates: impl Iterator<Item = PathBuf>,
    ) {
        for path in candidates {
            let path = paths::absolute(&path);
            if !self.sources.contains(&path) {
                self.sources_size = self.sources_size.saturating_add(path_size(&path));
                self.sources.push(path);
            }
        }
        self.refresh_output(formats);
    }

    /// Returns the currently selected writable format.
    #[must_use]
    pub fn format<'a>(&self, formats: &'a [FormatOption]) -> Option<&'a FormatOption> {
        formats.get(self.format_index)
    }

    /// Returns the selected compression method, or `None` for the provider default.
    #[must_use]
    pub fn method(&self, formats: &[FormatOption]) -> Option<String> {
        let format = self.format(formats)?;
        if self.method_index == 0 {
            None
        } else {
            format.methods.get(self.method_index - 1).cloned()
        }
    }

    /// Number of method choices, including the default.
    #[must_use]
    pub fn method_count(&self, formats: &[FormatOption]) -> usize {
        self.format(formats)
            .map_or(1, |format| format.methods.len() + 1)
    }
}

/// The flags that keep programmatically opened dialogs from reopening after dismissal.
#[derive(Default)]
pub struct DialogState {
    pub extract_open: bool,
    pub compress_open: bool,
    pub settings_open: bool,
    pub about_open: bool,
    pub password_open: bool,
    pub quit_open: bool,
}

/// Keeps a dialog open while its state exists, then detects dismissal.
fn ensure_open(ui: &mut Ui<'_>, key: &'static str, flag: &mut bool, present: bool) -> bool {
    if !present {
        *flag = false;
        return false;
    }
    if !*flag {
        ui.open_dialog(key);
        *flag = true;
    }
    ui.is_dialog_open(key)
}

fn dialog_error(ui: &mut Ui<'_>, error: &Option<String>) {
    if let Some(error) = error {
        let color = ui.theme().danger;
        ui.text(error).text_sm().text_color(color);
    }
}

impl XApp {
    /// Handles file-dialog results for every dialog in one place.
    pub(super) fn handle_file_dialogs(&mut self, ui: &mut Ui<'_>) {
        if let Some([path]) = ui.file_dialog_result("open-archive") {
            self.open_path(path.clone(), ui);
        }
        if let Some([path]) = ui.file_dialog_result("extract-destination")
            && let Some(dialog) = &mut self.extract_dialog
        {
            dialog.destination = path.display().to_string();
        }
        let formats = &self.formats;
        if let Some(paths) = ui.file_dialog_result("compress-add-files")
            && let Some(dialog) = &mut self.compress_dialog
        {
            dialog.add_sources(formats, paths.iter().filter(|path| path.is_file()).cloned());
        }
        if let Some(paths) = ui.file_dialog_result("compress-add-folders")
            && let Some(dialog) = &mut self.compress_dialog
        {
            dialog.add_sources(formats, paths.iter().filter(|path| path.is_dir()).cloned());
        }
        if let Some([path]) = ui.file_dialog_result("compress-output")
            && let Some(dialog) = &mut self.compress_dialog
        {
            dialog.output = path.display().to_string();
            dialog.output_is_auto = false;
        }
    }

    /// Renders the extract dialog.
    pub(super) fn ui_extract_dialog(&mut self, ui: &mut Ui<'_>) {
        let present = self.extract_dialog.is_some();
        if !ensure_open(
            ui,
            "extract-dialog",
            &mut self.dialogs.extract_open,
            present,
        ) {
            self.extract_dialog = None;
            return;
        }
        let mut cancel = false;
        let mut submit = false;
        let archive = self.archive.as_ref();
        {
            let Some(dialog) = self.extract_dialog.as_mut() else {
                return;
            };
            let title = t!("extract-title").to_string();
            let destination_label = t!("extract-destination").to_string();
            let browse_label = t!("extract-browse").to_string();
            let smart_label = t!("extract-smart").to_string();
            let overwrite_label_text = t!("extract-overwrite").to_string();
            let restore_label = t!("extract-restore-metadata").to_string();
            let open_label = t!("extract-open-after").to_string();
            let delete_label = t!("extract-delete-after").to_string();
            let advanced_label = t!("extract-advanced").to_string();
            let cancel_label = t!("action-cancel").to_string();
            let extract_label = t!("extract-button").to_string();
            let all_label = if dialog.selected.is_empty() {
                t!("extract-all").to_string()
            } else {
                t!("extract-selected", count = dialog.selected.len()).to_string()
            };
            let counts = all_label;
            let overwrite_options = [
                (OverwriteSetting::Error, t!("overwrite-stop").to_string()),
                (
                    OverwriteSetting::Replace,
                    t!("overwrite-replace").to_string(),
                ),
                (OverwriteSetting::Skip, t!("overwrite-skip").to_string()),
                (OverwriteSetting::Rename, t!("overwrite-rename").to_string()),
            ];
            ui.dialog("extract-dialog").title(title).children(|ui| {
                ui.field(destination_label).children(|ui| {
                    ui.row().w_fill().gap(8).items_center().children(|ui| {
                        ui.text_input(&mut dialog.destination).w_fill();
                        if ui.button(browse_label).outline().clicked() {
                            let mut file_dialog = FileDialog::open_folder()
                                .title(t!("extract-destination").to_string());
                            let destination = paths::input(&dialog.destination);
                            if destination.is_dir() {
                                file_dialog = file_dialog.directory(destination);
                            }
                            ui.show_file_dialog("extract-destination", file_dialog);
                        }
                    });
                });
                ui.switch(&mut dialog.smart, smart_label);
                if let Some(archive) = archive {
                    match resolved_layout(
                        archive,
                        &dialog.selected,
                        &dialog.destination,
                        dialog.smart,
                        dialog.overwrite,
                    ) {
                        Ok(layout) => {
                            ui.text(
                                t!("extract-resolved", path = layout.root.display().to_string())
                                    .to_string(),
                            )
                            .text_sm()
                            .muted();
                        }
                        Err(error) => {
                            let color = ui.theme().danger;
                            ui.text(error).text_sm().text_color(color);
                        }
                    }
                }
                ui.field(overwrite_label_text).children(|ui| {
                    ui.select(&mut dialog.overwrite, &overwrite_options)
                        .w_fill();
                });
                ui.switch(&mut dialog.open_after, open_label);
                ui.switch(&mut dialog.delete_after, delete_label);
                ui.collapsible(advanced_label).children(|ui| {
                    ui.switch(&mut dialog.restore_metadata, restore_label);
                });
                ui.text(counts).text_sm().muted();
                dialog_error(ui, &dialog.error);
                ui.row().w_fill().justify_end().gap(8).children(|ui| {
                    if ui.button(cancel_label).outline().clicked() {
                        cancel = true;
                    }
                    if ui.button(extract_label).primary().clicked() {
                        submit = true;
                    }
                });
            });
        }
        if !ui.is_dialog_open("extract-dialog") {
            self.extract_dialog = None;
            self.dialogs.extract_open = false;
            return;
        }
        if cancel {
            ui.close_dialog("extract-dialog");
            self.extract_dialog = None;
            self.dialogs.extract_open = false;
            return;
        }
        if submit {
            self.submit_extract_dialog(ui);
        }
    }

    fn submit_extract_dialog(&mut self, ui: &mut Ui<'_>) {
        let Some(dialog) = self.extract_dialog.as_ref() else {
            return;
        };
        if dialog.destination.trim().is_empty() {
            if let Some(dialog) = self.extract_dialog.as_mut() {
                dialog.error = Some(t!("extract-invalid-destination").to_string());
            }
            return;
        }
        let Some(archive) = self.archive.clone() else {
            self.set_error(t!("extract-no-archive").to_string());
            self.extract_dialog = None;
            self.dialogs.extract_open = false;
            ui.close_dialog("extract-dialog");
            return;
        };
        let layout = match resolved_layout(
            &archive,
            &dialog.selected,
            &dialog.destination,
            dialog.smart,
            dialog.overwrite,
        ) {
            Ok(layout) => layout,
            Err(error) => {
                if let Some(dialog) = self.extract_dialog.as_mut() {
                    dialog.error = Some(error);
                }
                return;
            }
        };
        let selected = dialog.selected.clone();
        let overwrite = dialog.overwrite;
        let restore_metadata = dialog.restore_metadata;
        let open_after = dialog.open_after.then_some(layout.root);
        let delete_after = dialog.delete_after;
        self.extract_dialog = None;
        self.dialogs.extract_open = false;
        ui.close_dialog("extract-dialog");
        self.start_extract_request(
            ui,
            archive,
            layout.destination,
            selected,
            overwrite,
            restore_metadata,
            open_after,
            delete_after,
        );
    }

    /// Renders the compress dialog.
    pub(super) fn ui_compress_dialog(&mut self, ui: &mut Ui<'_>) {
        let present = self.compress_dialog.is_some();
        if !ensure_open(
            ui,
            "compress-dialog",
            &mut self.dialogs.compress_open,
            present,
        ) {
            self.compress_dialog = None;
            return;
        }
        let formats = self.formats.clone();
        let format_options = formats
            .iter()
            .enumerate()
            .map(|(index, format)| (index, format.name.clone()))
            .collect::<Vec<_>>();
        let mut cancel = false;
        let mut submit = false;
        {
            let Some(dialog) = self.compress_dialog.as_mut() else {
                return;
            };
            let title = t!("compress-title").to_string();
            let sources_label = t!("compress-sources").to_string();
            let add_files = t!("compress-add-files").to_string();
            let add_folder = t!("compress-add-folder").to_string();
            let no_sources = t!("compress-no-sources").to_string();
            let output_label = t!("compress-output").to_string();
            let browse_label = t!("compress-browse").to_string();
            let format_label = t!("compress-format").to_string();
            let level_label_text = t!("compress-level").to_string();
            let method_label = t!("compress-method").to_string();
            let method_default = t!("compress-method-default").to_string();
            let password_label = t!("compress-password").to_string();
            let password_hint = t!("compress-password-placeholder").to_string();
            let headers_label = t!("compress-encrypt-headers").to_string();
            let solid_label = t!("compress-solid").to_string();
            let test_label = t!("compress-test").to_string();
            let advanced_label = t!("compress-advanced").to_string();
            let cancel_label = t!("action-cancel").to_string();
            let create_label = t!("compress-button").to_string();
            let levels = [
                (0, t!("level-store").to_string()),
                (1, t!("level-fastest").to_string()),
                (3, t!("level-fast").to_string()),
                (5, t!("level-normal").to_string()),
                (7, t!("level-maximum").to_string()),
                (9, t!("level-ultra").to_string()),
            ];
            let method_options = dialog
                .format(&formats)
                .map(|format| {
                    std::iter::once((0, method_default.clone()))
                        .chain(
                            format
                                .methods
                                .iter()
                                .enumerate()
                                .map(|(index, method)| (index + 1, method.clone())),
                        )
                        .collect::<Vec<_>>()
                })
                .unwrap_or_else(|| vec![(0, method_default.clone())]);
            if dialog.method_index >= method_options.len() {
                dialog.method_index = 0;
            }
            let sources_summary = t!(
                "source-summary",
                count = dialog.sources.len(),
                size = format_bytes(dialog.sources_size)
            )
            .to_string();
            let mut remove = None;
            let max_height = (ui.window_size().1 - 180.0).max(200.0);
            ui.dialog("compress-dialog").title(title).children(|ui| {
                let theme = ui.theme();
                ui.scroll()
                    .max_h(max_height)
                    .w_fill()
                    .gap(12)
                    .scrollbar(Scrollbar::Auto)
                    .children(|ui| {
                        ui.field(sources_label).children(|ui| {
                            if dialog.sources.is_empty() {
                                ui.text(no_sources).text_sm().muted();
                            } else {
                                ui.scroll()
                                    .h(96)
                                    .border(1, theme.border)
                                    .rounded(theme.radius)
                                    .p(6)
                                    .children(|ui| {
                                        for (index, source) in dialog.sources.iter().enumerate() {
                                            ui.row().w_fill().gap(6).items_center().children(
                                                |ui| {
                                                    let icon = if source.is_dir() {
                                                        IconName::Folder
                                                    } else {
                                                        entry_icon(
                                                            x_archive::EntryKind::File,
                                                            source.to_string_lossy().as_ref(),
                                                        )
                                                    };
                                                    ui.icon(icon)
                                                        .size(14)
                                                        .text_color(theme.muted_foreground);
                                                    ui.text(source.display())
                                                        .truncate()
                                                        .text_sm()
                                                        .w_fill();
                                                    if ui
                                                        .button(t!("compress-remove"))
                                                        .ghost()
                                                        .small()
                                                        .clicked()
                                                    {
                                                        remove = Some(index);
                                                    }
                                                },
                                            );
                                        }
                                    });
                            }
                            ui.row().gap(8).children(|ui| {
                                if ui
                                    .button(add_files)
                                    .outline()
                                    .small()
                                    .icon(IconName::FilePlus)
                                    .clicked()
                                {
                                    ui.show_file_dialog(
                                        "compress-add-files",
                                        with_directory(
                                            FileDialog::open_files(),
                                            output_directory(dialog),
                                        ),
                                    );
                                }
                                if ui
                                    .button(add_folder)
                                    .outline()
                                    .small()
                                    .icon(IconName::FolderPlus)
                                    .clicked()
                                {
                                    ui.show_file_dialog(
                                        "compress-add-folders",
                                        with_directory(
                                            FileDialog::open_folder(),
                                            output_directory(dialog),
                                        ),
                                    );
                                }
                            });
                            ui.text(sources_summary).text_sm().muted();
                        });
                        ui.field(output_label).children(|ui| {
                            ui.row().w_fill().gap(8).items_center().children(|ui| {
                                if ui.text_input(&mut dialog.output).w_fill().changed() {
                                    dialog.output_is_auto = false;
                                }
                                if ui.button(browse_label).outline().clicked() {
                                    let output = paths::input(&dialog.output);
                                    let file_name = output
                                        .file_name()
                                        .map(|name| name.to_string_lossy().into_owned())
                                        .unwrap_or_else(|| {
                                            dialog.format(&formats).map_or_else(
                                                || String::from("archive.zip"),
                                                |format| format!("archive.{}", format.extension),
                                            )
                                        });
                                    let file_dialog = FileDialog::save_file()
                                        .title(t!("compress-output").to_string())
                                        .file_name(file_name);
                                    let file_dialog = with_directory(
                                        file_dialog,
                                        output.parent().map(Path::to_owned),
                                    );
                                    ui.show_file_dialog("compress-output", file_dialog);
                                }
                            });
                        });
                        ui.row().w_fill().gap(12).children(|ui| {
                            ui.field(format_label).children(|ui| {
                                if ui
                                    .select(&mut dialog.format_index, &format_options)
                                    .w_fill()
                                    .changed()
                                {
                                    if dialog.output_is_auto {
                                        dialog.refresh_output(&formats);
                                    } else if let Some(format) = formats.get(dialog.format_index) {
                                        dialog.output =
                                            replace_extension(&dialog.output, &format.extension);
                                    }
                                    if dialog.method_index >= dialog.method_count(&formats) {
                                        dialog.method_index = 0;
                                    }
                                }
                            });
                            ui.field(level_label_text).children(|ui| {
                                ui.select(&mut dialog.level, &levels).w_fill();
                            });
                        });
                        ui.field(password_label).children(|ui| {
                            ui.text_input(&mut dialog.password)
                                .password()
                                .revealable()
                                .placeholder(password_hint)
                                .w_fill();
                        });
                        ui.collapsible(advanced_label).children(|ui| {
                            ui.field(method_label).children(|ui| {
                                ui.select(&mut dialog.method_index, &method_options)
                                    .w_fill();
                            });
                            ui.switch(&mut dialog.encrypt_headers, headers_label)
                                .disabled(dialog.password.is_empty());
                            ui.switch(&mut dialog.solid, solid_label);
                            ui.switch(&mut dialog.test_after, test_label);
                        });
                        dialog_error(ui, &dialog.error);
                    });
                ui.row().w_fill().justify_end().gap(8).children(|ui| {
                    if ui.button(cancel_label).outline().clicked() {
                        cancel = true;
                    }
                    if ui.button(create_label).primary().clicked() {
                        submit = true;
                    }
                });
            });
            if let Some(index) = remove
                && let Some(source) = dialog.sources.get(index).cloned()
            {
                dialog.sources.remove(index);
                dialog.sources_size = dialog.sources_size.saturating_sub(path_size(&source));
                dialog.refresh_output(&formats);
            }
        }
        if !ui.is_dialog_open("compress-dialog") {
            self.compress_dialog = None;
            self.dialogs.compress_open = false;
            return;
        }
        if cancel {
            ui.close_dialog("compress-dialog");
            self.compress_dialog = None;
            self.dialogs.compress_open = false;
            return;
        }
        if submit {
            self.submit_compress_dialog(ui);
        }
    }

    fn submit_compress_dialog(&mut self, ui: &mut Ui<'_>) {
        let formats = self.formats.clone();
        let Some(dialog) = self.compress_dialog.as_ref() else {
            return;
        };
        if dialog.sources.is_empty() {
            if let Some(dialog) = self.compress_dialog.as_mut() {
                dialog.error = Some(t!("compress-no-sources").to_string());
            }
            return;
        }
        if dialog.output.trim().is_empty() {
            if let Some(dialog) = self.compress_dialog.as_mut() {
                dialog.error = Some(t!("compress-invalid-output").to_string());
            }
            return;
        }
        let Some(format) = dialog.format(&formats).cloned() else {
            if let Some(dialog) = self.compress_dialog.as_mut() {
                dialog.error = Some(t!("error-no-format").to_string());
            }
            return;
        };
        let mut output = paths::input(dialog.output.trim());
        if output.file_name().is_none() {
            if let Some(dialog) = self.compress_dialog.as_mut() {
                dialog.error = Some(t!("compress-invalid-output").to_string());
            }
            return;
        }
        if output.exists() && output.is_dir() {
            if let Some(dialog) = self.compress_dialog.as_mut() {
                dialog.error = Some(t!("compress-output-is-folder").to_string());
            }
            return;
        }
        output.set_extension(&format.extension);
        if output.exists() && output.is_dir() {
            if let Some(dialog) = self.compress_dialog.as_mut() {
                dialog.error = Some(t!("compress-output-is-folder").to_string());
            }
            return;
        }
        let sources = dialog.sources.clone();
        if sources
            .iter()
            .any(|source| paths::absolute(source) == output)
        {
            if let Some(dialog) = self.compress_dialog.as_mut() {
                dialog.error = Some(t!("compress-output-is-source").to_string());
            }
            return;
        }
        let method = dialog.method(&formats);
        let level = dialog.level;
        let password =
            (!dialog.password.is_empty()).then(|| Password::new(dialog.password.clone()));
        let encrypt_headers = dialog.encrypt_headers && password.is_some();
        let solid = dialog.solid;
        let test_after = dialog.test_after;
        self.compress_dialog = None;
        self.dialogs.compress_open = false;
        ui.close_dialog("compress-dialog");
        let options = CreateOptions {
            compression_method: method,
            compression_level: Some(u32::from(level)),
            password,
            solid: solid.then_some(true),
            header_encryption: encrypt_headers,
            volume_size: None,
        };
        self.start_create_request(ui, sources, output, format.id, options, test_after);
    }

    /// Renders the settings sheet.
    pub(super) fn ui_settings_dialog(&mut self, ui: &mut Ui<'_>) {
        let present = self.settings_open;
        if !ensure_open(
            ui,
            "settings-dialog",
            &mut self.dialogs.settings_open,
            present,
        ) {
            self.settings_open = false;
            return;
        }
        let formats = self.formats.clone();
        let format_options = formats
            .iter()
            .map(|format| (format.id.as_str().to_owned(), format.name.clone()))
            .collect::<Vec<_>>();
        let mut changed = false;
        let mut close = false;
        let mut restore = false;
        let mut register_integration = false;
        let mut remove_integration = false;
        let mut open_log = false;
        {
            let settings = &mut self.settings;
            let method_options = std::iter::once((
                String::from("default"),
                t!("compress-method-default").to_string(),
            ))
            .chain(
                formats
                    .iter()
                    .find(|format| {
                        format
                            .id
                            .as_str()
                            .eq_ignore_ascii_case(&settings.archive.default_format)
                    })
                    .map(|format| {
                        format
                            .methods
                            .iter()
                            .map(|method| (method.clone(), method.clone()))
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default(),
            )
            .collect::<Vec<_>>();
            let mut method_value = settings
                .archive
                .compression_method
                .clone()
                .unwrap_or_else(|| String::from("default"));
            let levels = [
                (0u8, t!("level-store").to_string()),
                (1, t!("level-fastest").to_string()),
                (3, t!("level-fast").to_string()),
                (5, t!("level-normal").to_string()),
                (7, t!("level-maximum").to_string()),
                (9, t!("level-ultra").to_string()),
            ];
            let themes = [
                (ThemePreference::System, t!("theme-system").to_string()),
                (ThemePreference::Light, t!("theme-light").to_string()),
                (ThemePreference::Dark, t!("theme-dark").to_string()),
            ];
            let languages = [
                (
                    LanguagePreference::System,
                    t!("language-system").to_string(),
                ),
                (
                    LanguagePreference::English,
                    t!("language-english").to_string(),
                ),
                (LanguagePreference::ZhCn, t!("language-chinese").to_string()),
            ];
            let overwrite_options = [
                (OverwriteSetting::Error, t!("overwrite-stop").to_string()),
                (
                    OverwriteSetting::Replace,
                    t!("overwrite-replace").to_string(),
                ),
                (OverwriteSetting::Skip, t!("overwrite-skip").to_string()),
                (OverwriteSetting::Rename, t!("overwrite-rename").to_string()),
            ];
            let title = t!("settings-title").to_string();
            let close_label = t!("settings-close").to_string();
            let restore_label = t!("settings-restore-defaults").to_string();
            ui.sheet("settings-dialog").title(title).children(|ui| {
                ui.scroll().fill().children(|ui| {
                    ui.card().children(|ui| {
                        ui.heading(t!("settings-general").to_string());
                        ui.field(t!("settings-theme").to_string()).children(|ui| {
                            changed |= ui
                                .select(&mut settings.ui.theme, &themes)
                                .w_fill()
                                .changed();
                        });
                        ui.field(t!("settings-language").to_string())
                            .children(|ui| {
                                changed |= ui
                                    .select(&mut settings.ui.language, &languages)
                                    .w_fill()
                                    .changed();
                            });
                        changed |= ui
                            .checkbox(
                                &mut settings.ui.compact_layout,
                                t!("settings-compact").to_string(),
                            )
                            .changed();
                        changed |= ui
                            .checkbox(
                                &mut settings.ui.show_folder_pane,
                                t!("settings-show-tree").to_string(),
                            )
                            .changed();
                        changed |= ui
                            .checkbox(
                                &mut settings.ui.show_archive_path,
                                t!("settings-show-path").to_string(),
                            )
                            .changed();
                        ui.field(t!("settings-log-file").to_string())
                            .children(|ui| {
                                ui.row().w_fill().gap(8).items_center().children(|ui| {
                                    let label = logging::path().map_or_else(
                                        || t!("settings-log-unavailable").to_string(),
                                        |path| path.display().to_string(),
                                    );
                                    ui.text(label).text_sm().muted().truncate().w_fill();
                                    if ui
                                        .button(t!("settings-open-log"))
                                        .outline()
                                        .small()
                                        .clicked()
                                    {
                                        open_log = true;
                                    }
                                });
                            });
                    });
                    ui.card().children(|ui| {
                        ui.heading(t!("settings-compression").to_string());
                        ui.field(t!("settings-default-format").to_string())
                            .children(|ui| {
                                changed |= ui
                                    .select(&mut settings.archive.default_format, &format_options)
                                    .w_fill()
                                    .changed();
                            });
                        ui.field(t!("settings-level").to_string()).children(|ui| {
                            changed |= ui
                                .select(&mut settings.archive.compression_level, &levels)
                                .w_fill()
                                .changed();
                        });
                        ui.field(t!("settings-method").to_string()).children(|ui| {
                            changed |= ui
                                .select(&mut method_value, &method_options)
                                .w_fill()
                                .changed();
                        });
                        changed |= ui
                            .checkbox(
                                &mut settings.archive.test_after_create,
                                t!("settings-test-after").to_string(),
                            )
                            .changed();
                    });
                    ui.card().children(|ui| {
                        ui.heading(t!("settings-extraction").to_string());
                        changed |= ui
                            .checkbox(
                                &mut settings.extraction.smart,
                                t!("settings-smart").to_string(),
                            )
                            .changed();
                        ui.field(t!("settings-overwrite").to_string())
                            .children(|ui| {
                                changed |= ui
                                    .select(&mut settings.extraction.overwrite, &overwrite_options)
                                    .w_fill()
                                    .changed();
                            });
                        changed |= ui
                            .checkbox(
                                &mut settings.extraction.restore_metadata,
                                t!("settings-restore-metadata").to_string(),
                            )
                            .changed();
                        changed |= ui
                            .checkbox(
                                &mut settings.extraction.open_after,
                                t!("settings-open-after").to_string(),
                            )
                            .changed();
                        changed |= ui
                            .checkbox(
                                &mut settings.extraction.delete_after,
                                t!("settings-delete-after").to_string(),
                            )
                            .changed();
                    });
                    ui.card().children(|ui| {
                        ui.heading(t!("settings-security").to_string());
                        changed |= ui
                            .checkbox(
                                &mut settings.security.reject_links,
                                t!("settings-reject-links").to_string(),
                            )
                            .changed();
                    });
                    ui.card().children(|ui| {
                        let theme = ui.theme();
                        ui.heading(t!("settings-integration").to_string());
                        ui.text(t!("settings-integration-description"))
                            .text_sm()
                            .muted();
                        let installed = integration::file_manager_integration_installed();
                        ui.row()
                            .w_fill()
                            .justify_between()
                            .items_center()
                            .children(|ui| {
                                let status = if installed {
                                    t!("settings-integration-installed").to_string()
                                } else {
                                    t!("settings-integration-not-installed").to_string()
                                };
                                ui.text(status).text_sm().text_color(if installed {
                                    theme.success
                                } else {
                                    theme.muted_foreground
                                });
                                let label = if installed {
                                    t!("settings-integration-remove").to_string()
                                } else {
                                    t!("settings-integration-register").to_string()
                                };
                                if ui.button(label).outline().small().clicked() {
                                    if installed {
                                        remove_integration = true;
                                    } else {
                                        register_integration = true;
                                    }
                                }
                            });
                    });
                });
                ui.row().w_fill().justify_between().children(|ui| {
                    if ui.button(restore_label).outline().clicked() {
                        restore = true;
                    }
                    if ui.button(close_label).primary().clicked() {
                        close = true;
                    }
                });
            });
            if method_value == "default" {
                settings.archive.compression_method = None;
            } else {
                settings.archive.compression_method = Some(method_value);
            }
        }
        if register_integration {
            match integration::install_file_manager_integration() {
                Ok(path) => {
                    logging::info(format_args!(
                        "file manager integration registered: {}",
                        path.display()
                    ));
                    self.set_status(t!("settings-integration-registered").to_string());
                    self.toast = Some((self.status.clone(), false));
                }
                Err(error) => {
                    self.set_error(t!("settings-integration-failed", message = error).to_string());
                }
            }
        }
        if remove_integration {
            match integration::remove_file_manager_integration() {
                Ok(()) => {
                    logging::info(format_args!("file manager integration removed"));
                    self.set_status(t!("settings-integration-removed").to_string());
                    self.toast = Some((self.status.clone(), false));
                }
                Err(error) => {
                    self.set_error(t!("settings-integration-failed", message = error).to_string());
                }
            }
        }
        if open_log && let Some(path) = logging::path() {
            logging::info(format_args!("open log folder {}", path.display()));
            if let Err(error) = integration::open_containing_folder(&path) {
                self.set_error(t!("error-open-location", message = error.to_string()).to_string());
            }
        }
        if !ui.is_dialog_open("settings-dialog") {
            self.settings_open = false;
            self.dialogs.settings_open = false;
            return;
        }
        if restore {
            let recents = std::mem::take(&mut self.settings.ui.recent_archives);
            self.settings = SettingsFile::default();
            self.settings.ui.recent_archives = recents;
            changed = true;
        }
        if changed {
            self.apply_settings(ui);
            self.save_settings(ui);
        }
        if close {
            ui.close_dialog("settings-dialog");
            self.settings_open = false;
            self.dialogs.settings_open = false;
        }
    }

    /// Renders the password dialog.
    pub(super) fn ui_password_dialog(&mut self, ui: &mut Ui<'_>) {
        if self.pending_password.is_none() {
            if self.dialogs.password_open {
                self.dialogs.password_open = false;
                ui.close_dialog("password-dialog");
            }
            return;
        }
        if !ensure_open(ui, "password-dialog", &mut self.dialogs.password_open, true) {
            self.cancel_password(ui);
            return;
        }
        let mut cancel = false;
        let mut submit = false;
        {
            let Some(pending) = self.pending_password.as_mut() else {
                return;
            };
            let title = t!("password-title").to_string();
            let message = if pending.retry {
                t!("password-retry").to_string()
            } else {
                t!("password-message").to_string()
            };
            let placeholder = t!("password-placeholder").to_string();
            let cancel_label = t!("action-cancel").to_string();
            let ok_label = t!("password-ok").to_string();
            ui.dialog("password-dialog").title(title).children(|ui| {
                ui.text(message).text_sm().muted();
                let submitted = ui
                    .text_input(&mut pending.input)
                    .password()
                    .revealable()
                    .placeholder(placeholder)
                    .autofocus()
                    .submitted();
                if submitted {
                    submit = true;
                }
                ui.row().w_fill().justify_end().gap(8).children(|ui| {
                    if ui.button(cancel_label).outline().clicked() {
                        cancel = true;
                    }
                    if ui.button(ok_label).primary().clicked() {
                        submit = true;
                    }
                });
            });
        }
        if !ui.is_dialog_open("password-dialog") {
            self.cancel_password(ui);
            return;
        }
        if cancel {
            self.cancel_password(ui);
            return;
        }
        if submit {
            let Some(pending) = self.pending_password.as_ref() else {
                return;
            };
            let password = if pending.input.is_empty() {
                None
            } else {
                Some(Password::new(pending.input.clone()))
            };
            pending.answer(password.clone());
            self.pending_password = None;
            self.dialogs.password_open = false;
            ui.close_dialog("password-dialog");
            if password.is_none() {
                self.cancel_job();
            }
        }
    }

    fn cancel_password(&mut self, ui: &mut Ui<'_>) {
        if let Some(pending) = self.pending_password.take() {
            pending.answer(None);
        }
        self.cancel_job();
        self.dialogs.password_open = false;
        ui.close_dialog("password-dialog");
    }

    /// Renders the progress card over the browser.
    pub(super) fn ui_progress(&mut self, ui: &mut Ui<'_>) {
        let Some(job) = self.job.as_ref() else {
            return;
        };
        if matches!(job.kind, OperationKind::List | OperationKind::Detect) {
            return;
        }
        let title = match job.kind {
            OperationKind::Extract => t!("progress-extracting").to_string(),
            OperationKind::Create | OperationKind::Update => t!("progress-creating").to_string(),
            OperationKind::Test => t!("progress-testing").to_string(),
            OperationKind::List | OperationKind::Detect => t!("progress-opening").to_string(),
        };
        let fraction = job.fraction().unwrap_or(0.0);
        let detail = match (job.total, job.remaining()) {
            (Some(total), Some(remaining)) => t!(
                "progress-detail",
                done = format_bytes(job.processed),
                total = format_bytes(total),
                speed = format_speed(job.speed()),
                elapsed = format_duration(job.started.elapsed().as_secs()),
                remaining = format_duration(remaining)
            )
            .to_string(),
            _ => t!(
                "progress-detail-unknown",
                done = format_bytes(job.processed),
                speed = format_speed(job.speed()),
                elapsed = format_duration(job.started.elapsed().as_secs())
            )
            .to_string(),
        };
        let current = job.current.clone();
        let cancelling = job.cancelling;
        let cancel_label = t!("progress-cancel").to_string();
        let mut cancel = false;
        let theme = ui.theme();
        let panel = Style::column()
            .w(520)
            .p(20)
            .gap(12)
            .bg(theme.surface)
            .rounded(theme.radius_lg)
            .border(1, theme.border)
            .shadow(24, 8, theme.shadow);
        ui.overlay(Place::Center).children(|ui| {
            ui.container(panel).children(|ui| {
                ui.row()
                    .w_fill()
                    .justify_between()
                    .items_center()
                    .children(|ui| {
                        ui.text(title).font_medium();
                        ui.text(format!("{:.0}%", fraction * 100.0))
                            .text_sm()
                            .muted();
                    });
                ui.progress(fraction).w_fill();
                ui.text(detail).text_sm().muted();
                if let Some(current) = &current {
                    ui.text(t!("progress-current", name = current).to_string())
                        .text_sm()
                        .truncate()
                        .muted();
                }
                ui.row().w_fill().justify_end().children(|ui| {
                    if ui
                        .button(if cancelling {
                            t!("status-cancelling").to_string()
                        } else {
                            cancel_label
                        })
                        .outline()
                        .disabled(cancelling)
                        .clicked()
                    {
                        cancel = true;
                    }
                });
            });
        });
        if cancel {
            self.cancel_job();
        }
    }

    /// Renders the about dialog.
    pub(super) fn ui_about_dialog(&mut self, ui: &mut Ui<'_>) {
        let present = self.about_open;
        if !ensure_open(ui, "about-dialog", &mut self.dialogs.about_open, present) {
            self.about_open = false;
            return;
        }
        let mut close = false;
        {
            let title = t!("about-title").to_string();
            let description = t!("about-description").to_string();
            let version = t!("about-version", version = env!("CARGO_PKG_VERSION")).to_string();
            let license = t!("about-license").to_string();
            let close_label = t!("about-close").to_string();
            ui.dialog("about-dialog").title(title).children(|ui| {
                ui.text(description).muted();
                ui.text(version).text_sm();
                ui.text(license).text_sm().muted();
                ui.row().w_fill().justify_end().children(|ui| {
                    if ui.button(close_label).primary().clicked() {
                        close = true;
                    }
                });
            });
        }
        if !ui.is_dialog_open("about-dialog") || close {
            ui.close_dialog("about-dialog");
            self.about_open = false;
            self.dialogs.about_open = false;
        }
    }

    /// Renders the quit confirmation while a job is running.
    pub(super) fn ui_quit_dialog(&mut self, ui: &mut Ui<'_>) {
        if !self.confirm_quit {
            return;
        }
        let present = true;
        if !ensure_open(ui, "quit-dialog", &mut self.dialogs.quit_open, present) {
            self.confirm_quit = false;
            return;
        }
        let confirmed = ui
            .alert_dialog("quit-dialog", t!("confirm-quit-title").to_string())
            .description(t!("confirm-quit-body").to_string())
            .confirm(t!("confirm-quit").to_string())
            .cancel(t!("confirm-keep").to_string())
            .danger()
            .confirmed();
        if confirmed {
            self.confirm_quit = false;
            self.quit_confirmed = true;
            self.cancel_job();
            self.save_geometry();
            ui.quit();
        }
    }
}

fn path_size(path: &Path) -> u64 {
    let Ok(metadata) = std::fs::symlink_metadata(path) else {
        return 0;
    };
    if metadata.is_file() {
        return metadata.len();
    }
    if !metadata.is_dir() {
        return 0;
    }
    let Ok(entries) = std::fs::read_dir(path) else {
        return 0;
    };
    entries
        .filter_map(Result::ok)
        .map(|entry| path_size(&entry.path()))
        .sum()
}

fn with_directory(dialog: FileDialog, directory: Option<PathBuf>) -> FileDialog {
    match directory.filter(|directory| directory.is_dir()) {
        Some(directory) => dialog.directory(directory),
        None => dialog,
    }
}

fn output_directory(dialog: &CompressDialog) -> Option<PathBuf> {
    paths::input(&dialog.output).parent().map(Path::to_owned)
}

/// Returns `path` with `extension`, replacing an existing one.
#[must_use]
pub fn replace_extension(path: &str, extension: &str) -> String {
    let mut path = PathBuf::from(path);
    if path.file_name().is_none() {
        return path.display().to_string();
    }
    path.set_extension(extension);
    path.display().to_string()
}

#[cfg(test)]
mod tests {
    use super::replace_extension;

    #[test]
    fn format_changes_replace_the_extension() {
        assert_eq!(replace_extension("photo.zip", "7z"), "photo.7z");
        assert_eq!(replace_extension("notes", "zip"), "notes.zip");
        assert_eq!(replace_extension("notes.tar", "zip"), "notes.zip");
    }
}
