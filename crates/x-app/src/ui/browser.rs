//! Main archive browser: menus, toolbar, folder tree, file table and status bar.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::time::SystemTime;

use cpui::{Align, IconName, Key, Place, Shortcut, Sort, Style, TableColumn, TreeUi, Ui, t};
use x_archive::{ArchiveEntry, EntryKind};

use super::XApp;
use super::archive::LoadedArchive;
use super::format::{entry_icon, format_bytes, type_label};

/// A command chosen from a menu or the toolbar.
#[derive(Clone, Copy)]
pub(super) enum BrowserAction {
    OpenArchive,
    NewArchive,
    OpenEntry,
    Extract,
    ExtractHere,
    ExtractHereSmart,
    ExtractNamedFolder,
    Test,
    OpenLocation,
    CopyNames,
    Refresh,
    FocusFilter,
    CloseArchive,
    OpenSettings,
    SelectAll,
    ToggleFolderPane,
    ToggleArchivePath,
    ToggleCompact,
    About,
    Quit,
}

/// One visible row in the entry table.
struct EntryRow {
    name: String,
    full: String,
    kind: EntryKind,
    size: Option<u64>,
    packed: Option<u64>,
    modified: Option<SystemTime>,
    encrypted: bool,
}

impl XApp {
    pub(super) fn ui_browser(&mut self, ui: &mut Ui<'_>) {
        self.ui_menu_bar(ui);
        self.ui_toolbar(ui);
        if self.archive.is_some() {
            self.ui_breadcrumb(ui);
            self.ui_archive_body(ui);
        } else {
            self.ui_welcome(ui);
        }
        self.ui_status_bar(ui);
        self.ui_drop_hint(ui);
    }

    fn ui_menu_bar(&mut self, ui: &mut Ui<'_>) {
        let mut action = None;
        let mut recent_open = None;
        let mut clear_recent = false;
        let recents = self.settings.ui.recent_archives.clone();
        let has_archive = self.archive.is_some();
        let has_selection = !self.selected.is_empty();
        let busy = self.job.is_some();
        let mut minimize = false;
        let mut maximize = false;
        let mut close = false;
        let maximized = ui.window_maximized();
        let theme = ui.theme();
        ui.container(
            Style::row()
                .w_fill()
                .h(36)
                .px(4)
                .items_center()
                .bg(theme.surface)
                .border(1, theme.border),
        )
        .children(|ui| {
            menu_trigger(ui, t!("menu-file"), |ui| {
                if ui
                    .menu_item(t!("menu-open"))
                    .shortcut(Shortcut::command('o'))
                    .disabled(busy)
                    .clicked()
                {
                    action = Some(BrowserAction::OpenArchive);
                }
                if ui
                    .menu_item(t!("menu-new"))
                    .shortcut(Shortcut::command('n'))
                    .disabled(busy)
                    .clicked()
                {
                    action = Some(BrowserAction::NewArchive);
                }
                ui.submenu(t!("menu-recent")).children(|ui| {
                    if recents.is_empty() {
                        ui.menu_item(t!("menu-recent-empty")).disabled(true);
                    } else {
                        for path in recents.iter().take(crate::ui::RECENT_LIMIT) {
                            let path = PathBuf::from(path);
                            let label = path.file_name().map_or_else(
                                || path.display().to_string(),
                                |name| name.to_string_lossy().into_owned(),
                            );
                            if ui.menu_item(label).disabled(busy).clicked() {
                                recent_open = Some(path.clone());
                            }
                        }
                        ui.menu_separator();
                        if ui.menu_item(t!("menu-clear-recent")).clicked() {
                            clear_recent = true;
                        }
                    }
                });
                ui.menu_separator();
                if ui
                    .menu_item(t!("menu-extract"))
                    .shortcut(Shortcut::command('e'))
                    .disabled(!has_archive || busy)
                    .clicked()
                {
                    action = Some(BrowserAction::Extract);
                }
                if ui
                    .menu_item(t!("menu-extract-here"))
                    .shortcut(Shortcut::command('c').shift())
                    .disabled(!has_archive || busy)
                    .clicked()
                {
                    action = Some(BrowserAction::ExtractHere);
                }
                if ui
                    .menu_item(t!("menu-extract-smart"))
                    .shortcut(Shortcut::command('s').shift())
                    .disabled(!has_archive || busy)
                    .clicked()
                {
                    action = Some(BrowserAction::ExtractHereSmart);
                }
                if ui
                    .menu_item(t!("menu-extract-named"))
                    .disabled(!has_archive || busy)
                    .clicked()
                {
                    action = Some(BrowserAction::ExtractNamedFolder);
                }
                if ui
                    .menu_item(t!("menu-test"))
                    .shortcut(Shortcut::command('t'))
                    .disabled(!has_archive || busy)
                    .clicked()
                {
                    action = Some(BrowserAction::Test);
                }
                if ui
                    .menu_item(t!("menu-open-location"))
                    .shortcut(Shortcut::command('o').shift())
                    .disabled(!has_archive)
                    .clicked()
                {
                    action = Some(BrowserAction::OpenLocation);
                }
                ui.menu_separator();
                if ui
                    .menu_item(t!("menu-close"))
                    .shortcut(Shortcut::new(Key::F4))
                    .disabled(!has_archive || busy)
                    .clicked()
                {
                    action = Some(BrowserAction::CloseArchive);
                }
                ui.menu_separator();
                if ui.menu_item(t!("menu-quit")).clicked() {
                    action = Some(BrowserAction::Quit);
                }
            });
            menu_trigger(ui, t!("menu-edit"), |ui| {
                if ui
                    .menu_item(t!("menu-find"))
                    .shortcut(Shortcut::command('f'))
                    .clicked()
                {
                    action = Some(BrowserAction::FocusFilter);
                }
                if ui
                    .menu_item(t!("menu-select-all"))
                    .shortcut(Shortcut::command('a'))
                    .disabled(!has_archive)
                    .clicked()
                {
                    action = Some(BrowserAction::SelectAll);
                }
                if ui
                    .menu_item(t!("menu-copy-names"))
                    .disabled(!has_selection)
                    .clicked()
                {
                    action = Some(BrowserAction::CopyNames);
                }
                ui.menu_separator();
                if ui
                    .menu_item(t!("menu-settings"))
                    .shortcut(Shortcut::command(','))
                    .clicked()
                {
                    action = Some(BrowserAction::OpenSettings);
                }
            });
            menu_trigger(ui, t!("menu-view"), |ui| {
                if ui
                    .menu_item(t!("menu-show-tree"))
                    .checked(self.settings.ui.show_folder_pane)
                    .clicked()
                {
                    action = Some(BrowserAction::ToggleFolderPane);
                }
                if ui
                    .menu_item(t!("menu-show-path"))
                    .checked(self.settings.ui.show_archive_path)
                    .clicked()
                {
                    action = Some(BrowserAction::ToggleArchivePath);
                }
                if ui
                    .menu_item(t!("menu-compact"))
                    .checked(self.settings.ui.compact_layout)
                    .clicked()
                {
                    action = Some(BrowserAction::ToggleCompact);
                }
                ui.menu_separator();
                if ui
                    .menu_item(t!("menu-refresh"))
                    .shortcut(Shortcut::new(Key::F5))
                    .disabled(!has_archive || busy)
                    .clicked()
                {
                    action = Some(BrowserAction::Refresh);
                }
            });
            menu_trigger(ui, t!("menu-help"), |ui| {
                if ui.menu_item(t!("menu-about")).clicked() {
                    action = Some(BrowserAction::About);
                }
            });
            ui.container(Style::row().h_fill().w_fill())
                .drag_window()
                .children(|_| {});
            if window_button(
                ui,
                IconName::Minus,
                WindowButtonKind::Normal,
                t!("window-minimize").to_string(),
            ) {
                minimize = true;
            }
            if window_button(
                ui,
                if maximized {
                    IconName::WindowRestore
                } else {
                    IconName::WindowMaximize
                },
                WindowButtonKind::Normal,
                if maximized {
                    t!("window-restore").to_string()
                } else {
                    t!("window-maximize").to_string()
                },
            ) {
                maximize = true;
            }
            if window_button(
                ui,
                IconName::Close,
                WindowButtonKind::Close,
                t!("window-close").to_string(),
            ) {
                close = true;
            }
        });
        if clear_recent {
            self.clear_recent();
        }
        if let Some(path) = recent_open {
            self.start_load(path, ui);
        } else if let Some(action) = action {
            self.run_browser_action(action, ui);
        }
        if minimize {
            ui.minimize_window();
        }
        if maximize {
            ui.set_window_maximized(!maximized);
        }
        if close {
            ui.request_close();
        }
    }

    fn ui_toolbar(&mut self, ui: &mut Ui<'_>) {
        let has_archive = self.archive.is_some();
        let busy = self.job.is_some();
        let mut action = None;
        let theme = ui.theme();
        ui.container(
            Style::row()
                .w_fill()
                .px(10)
                .py(6)
                .gap(4)
                .items_center()
                .border(1, theme.border)
                .bg(theme.surface),
        )
        .children(|ui| {
            if toolbar_button(ui, t!("action-open"), IconName::FileOpen, !busy, false) {
                action = Some(BrowserAction::OpenArchive);
            }
            if toolbar_button(ui, t!("action-create"), IconName::FilePlus, !busy, false) {
                action = Some(BrowserAction::NewArchive);
            }
            if toolbar_button(
                ui,
                t!("action-extract"),
                IconName::Package,
                has_archive && !busy,
                true,
            ) {
                action = Some(BrowserAction::Extract);
            }
            let extract_menu = ui
                .button(t!("action-extract-more"))
                .icon(IconName::ChevronDown)
                .small()
                .ghost()
                .icon_only()
                .tooltip(t!("action-extract-more").to_string())
                .disabled(!has_archive || busy)
                .response();
            ui.dropdown_menu(&extract_menu).children(|ui| {
                if ui
                    .menu_item(t!("menu-extract"))
                    .shortcut(Shortcut::command('e'))
                    .clicked()
                {
                    action = Some(BrowserAction::Extract);
                }
                if ui
                    .menu_item(t!("menu-extract-here"))
                    .shortcut(Shortcut::command('c').shift())
                    .clicked()
                {
                    action = Some(BrowserAction::ExtractHere);
                }
                if ui
                    .menu_item(t!("menu-extract-smart"))
                    .shortcut(Shortcut::command('s').shift())
                    .clicked()
                {
                    action = Some(BrowserAction::ExtractHereSmart);
                }
                if ui.menu_item(t!("menu-extract-named")).clicked() {
                    action = Some(BrowserAction::ExtractNamedFolder);
                }
            });
            if toolbar_button(
                ui,
                t!("action-test"),
                IconName::Success,
                has_archive && !busy,
                false,
            ) {
                action = Some(BrowserAction::Test);
            }
            if toolbar_icon_button(
                ui,
                t!("action-open-location").to_string(),
                IconName::FolderOpen,
                has_archive,
            ) {
                action = Some(BrowserAction::OpenLocation);
            }
            ui.spacer();
            let filter = ui
                .text_input(&mut self.filter)
                .placeholder(t!("filter-placeholder"))
                .icon(IconName::Search)
                .clearable()
                .small()
                .w(220)
                .response();
            self.filter_focused = filter.focused();
            if self.focus_filter {
                ui.focus(&filter);
                self.focus_filter = false;
            }
            if filter.changed() {
                self.select_visible_after_filter();
            }
            if ui
                .button(t!("action-settings"))
                .icon(IconName::Settings)
                .ghost()
                .small()
                .clicked()
            {
                action = Some(BrowserAction::OpenSettings);
            }
        });
        if let Some(action) = action {
            self.run_browser_action(action, ui);
        }
    }

    fn ui_welcome(&mut self, ui: &mut Ui<'_>) {
        let mut open = false;
        let mut create = false;
        let mut clear = false;
        let mut recent_open = None;
        let recents = self.settings.ui.recent_archives.clone();
        let busy = self.is_busy();
        let description = format!("{} {}", t!("welcome-description"), t!("welcome-drop"));
        ui.empty(t!("welcome-title"))
            .icon(IconName::Zipper)
            .description(description)
            .children(|ui| {
                ui.column().w(400).gap(12).items_center().children(|ui| {
                    ui.row().gap(8).children(|ui| {
                        if ui
                            .button(t!("welcome-open"))
                            .primary()
                            .icon(IconName::FileOpen)
                            .disabled(busy)
                            .clicked()
                        {
                            open = true;
                        }
                        if ui
                            .button(t!("welcome-create"))
                            .outline()
                            .icon(IconName::FilePlus)
                            .disabled(busy)
                            .clicked()
                        {
                            create = true;
                        }
                    });
                    if !recents.is_empty() {
                        ui.container(Style::column().w_fill().gap(2).pt(4))
                            .children(|ui| {
                                ui.row()
                                    .w_fill()
                                    .justify_between()
                                    .items_center()
                                    .children(|ui| {
                                        ui.text(t!("recent-title")).text_sm().muted();
                                        if ui.button(t!("recent-clear")).ghost().small().clicked() {
                                            clear = true;
                                        }
                                    });
                                for path in recents.iter().take(5) {
                                    let path = PathBuf::from(path);
                                    let label = path.file_name().map_or_else(
                                        || path.display().to_string(),
                                        |name| name.to_string_lossy().into_owned(),
                                    );
                                    if ui
                                        .button(label)
                                        .icon(IconName::FileArchive)
                                        .ghost()
                                        .small()
                                        .disabled(busy)
                                        .tooltip(path.display().to_string())
                                        .clicked()
                                    {
                                        recent_open = Some(path.clone());
                                    }
                                }
                            });
                    }
                });
            });
        if open {
            self.run_browser_action(BrowserAction::OpenArchive, ui);
        }
        if create {
            self.run_browser_action(BrowserAction::NewArchive, ui);
        }
        if clear {
            self.clear_recent();
        }
        if let Some(path) = recent_open {
            self.start_load(path, ui);
        }
    }

    fn ui_breadcrumb(&mut self, ui: &mut Ui<'_>) {
        let Some(archive) = self.archive.as_ref() else {
            return;
        };
        let root_label = if self.settings.ui.show_archive_path {
            archive.path.display().to_string()
        } else {
            archive.path.file_name().map_or_else(
                || archive.path.display().to_string(),
                |name| name.to_string_lossy().into_owned(),
            )
        };
        let mut segments = vec![(root_label, String::new())];
        let mut current = String::new();
        for component in self.prefix.split('/').filter(|part| !part.is_empty()) {
            if !current.is_empty() {
                current.push('/');
            }
            current.push_str(component);
            segments.push((component.to_owned(), current.clone()));
        }
        let summary = t!("entries-summary", count = archive.entries.len()).to_string();
        let theme = ui.theme();
        let mut navigate = None;
        ui.container(
            Style::row()
                .w_fill()
                .h(36)
                .px(10)
                .gap(4)
                .items_center()
                .border(1, theme.border)
                .bg(theme.background),
        )
        .children(|ui| {
            let can_go_up = !self.prefix.is_empty();
            if ui
                .button(t!("action-up"))
                .icon(IconName::ArrowUp)
                .ghost()
                .small()
                .icon_only()
                .tooltip(t!("action-up").to_string())
                .disabled(!can_go_up)
                .clicked()
            {
                navigate = Some(super::format::parent_prefix(&self.prefix));
            }
            for (index, (label, target)) in segments.into_iter().enumerate() {
                if index > 0 {
                    ui.text("›").text_sm().muted();
                }
                let current = target == self.prefix;
                let button = ui.button(label).ghost().small();
                let button = if current { button.primary() } else { button };
                if button.clicked() {
                    navigate = Some(target);
                }
            }
            ui.spacer();
            ui.text(summary).text_sm().muted();
        });
        if let Some(prefix) = navigate {
            self.navigate_to(prefix);
        }
    }

    fn ui_archive_body(&mut self, ui: &mut Ui<'_>) {
        let show_tree = self.settings.ui.show_folder_pane;
        if !show_tree {
            self.ui_table(ui);
            return;
        }
        let theme = ui.theme();
        let mut navigate = None;
        ui.row().fill().children(|ui| {
            ui.container(Style::column().w(220).h_fill().p(6).bg(theme.surface))
                .children(|ui| {
                    navigate = self.ui_folder_tree(ui);
                });
            ui.vertical_separator();
            ui.column().fill().children(|ui| {
                if let Some(prefix) = self.ui_table(ui) {
                    navigate = Some(prefix);
                }
            });
        });
        if let Some(prefix) = navigate {
            self.navigate_to(prefix);
        }
    }

    fn ui_folder_tree(&mut self, ui: &mut Ui<'_>) -> Option<String> {
        let Some(archive) = self.archive.as_ref() else {
            return None;
        };
        let folders = archive.folders.clone();
        let root_label = archive.path.file_name().map_or_else(
            || archive.path.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        );
        let mut selected = self.tree_selected.clone();
        let mut expanded = self.expanded.clone();
        let mut navigate = None;
        ui.tree(&mut selected)
            .expanded(&mut expanded)
            .children(|tree| {
                let item = tree.item(String::new(), root_label).icon(IconName::Zipper);
                let response = if folders.contains_key("") {
                    item.children(|tree| {
                        render_folder_children(tree, &folders, "", &mut navigate);
                    })
                } else {
                    item.show()
                };
                if response.changed() || response.submitted() {
                    navigate = Some(String::new());
                }
            });
        self.expanded = expanded;
        self.tree_selected = navigate.clone().or(selected);
        navigate
    }

    fn ui_table(&mut self, ui: &mut Ui<'_>) -> Option<String> {
        let sort = self.sort;
        let archive = self.archive.as_ref()?;
        let rows = visible_rows(archive, &self.prefix, &self.filter, sort);
        let mut selection = rows
            .iter()
            .enumerate()
            .filter(|(_, row)| self.selected.contains(&row.full))
            .map(|(index, _)| index)
            .collect::<BTreeSet<_>>();
        let titles = [
            t!("column-name").to_string(),
            t!("column-size").to_string(),
            t!("column-packed").to_string(),
            t!("column-modified").to_string(),
            t!("column-type").to_string(),
        ];
        let columns = [
            TableColumn::new(&titles[0]).w_fill().sortable(),
            TableColumn::new(&titles[1])
                .w(76)
                .align(Align::End)
                .sortable(),
            TableColumn::new(&titles[2])
                .w(76)
                .align(Align::End)
                .sortable(),
            TableColumn::new(&titles[3]).w(128).sortable(),
            TableColumn::new(&titles[4]).w(76),
        ];
        let row_height = if self.settings.ui.compact_layout {
            24
        } else {
            28
        };
        let table = ui
            .table(&columns, rows.len())
            .row_height(row_height)
            .h_fill()
            .selection(&mut selection)
            .sort(&mut self.sort)
            .show(|row, index| {
                let Some(entry) = rows.get(index) else {
                    return;
                };
                row.cell(|ui| {
                    ui.row().w_fill().gap(6).items_center().children(|ui| {
                        let theme = ui.theme();
                        ui.icon(entry_icon(entry.kind, &entry.name))
                            .size(14)
                            .text_color(theme.muted_foreground);
                        ui.text(&entry.name).truncate();
                        if entry.encrypted {
                            ui.icon(IconName::Lock)
                                .size(12)
                                .text_color(theme.muted_foreground);
                        }
                    });
                });
                row.text(entry.size.map_or_else(|| String::from("—"), format_bytes))
                    .muted();
                row.text(entry.packed.map_or_else(|| String::from("—"), format_bytes))
                    .muted();
                row.text(
                    entry
                        .modified
                        .map_or_else(|| String::from("—"), super::format::format_timestamp),
                )
                .muted();
                row.text(type_label(entry.kind, &entry.name)).muted();
            });
        if selection.is_empty() {
            self.selected.clear();
        } else {
            self.selected = selection
                .iter()
                .filter_map(|&index| rows.get(index).map(|row| row.full.clone()))
                .collect();
        }
        let mut action = None;
        let response = table.response();
        let single = self.selected.len() == 1;
        ui.context_menu(&response).children(|ui| {
            if ui
                .menu_item(t!("menu-open-entry"))
                .shortcut(Shortcut::new(Key::Enter))
                .disabled(!single || self.job.is_some())
                .clicked()
            {
                action = Some(BrowserAction::OpenEntry);
            }
            ui.menu_separator();
            if ui
                .menu_item(t!("menu-extract"))
                .shortcut(Shortcut::command('e'))
                .disabled(self.job.is_some())
                .clicked()
            {
                action = Some(BrowserAction::Extract);
            }
            if ui
                .menu_item(t!("menu-extract-here"))
                .shortcut(Shortcut::command('c').shift())
                .disabled(self.job.is_some())
                .clicked()
            {
                action = Some(BrowserAction::ExtractHere);
            }
            if ui
                .menu_item(t!("menu-extract-smart"))
                .shortcut(Shortcut::command('s').shift())
                .disabled(self.job.is_some())
                .clicked()
            {
                action = Some(BrowserAction::ExtractHereSmart);
            }
            if ui
                .menu_item(t!("menu-extract-named"))
                .disabled(self.job.is_some())
                .clicked()
            {
                action = Some(BrowserAction::ExtractNamedFolder);
            }
            ui.menu_separator();
            if ui
                .menu_item(t!("menu-test"))
                .shortcut(Shortcut::command('t'))
                .disabled(self.job.is_some())
                .clicked()
            {
                action = Some(BrowserAction::Test);
            }
            ui.menu_separator();
            if ui.menu_item(t!("menu-open-location")).clicked() {
                action = Some(BrowserAction::OpenLocation);
            }
            if ui
                .menu_item(t!("menu-copy-names"))
                .disabled(self.selected.is_empty())
                .clicked()
            {
                action = Some(BrowserAction::CopyNames);
            }
            ui.menu_separator();
            if ui
                .menu_item(t!("menu-select-all"))
                .shortcut(Shortcut::command('a'))
                .clicked()
            {
                action = Some(BrowserAction::SelectAll);
            }
        });
        if table.sort_changed() {
            self.status = self.i18n_status_ready();
        }
        let activated = table.activated();
        let had_action = action.is_some();
        if let Some(action) = action {
            self.run_browser_action(action, ui);
        }
        if !had_action && let Some(row) = activated.and_then(|index| rows.get(index)) {
            if row.kind == EntryKind::Directory {
                return Some(row.full.clone());
            }
            let name = row.full.clone();
            self.open_entry(ui, name);
        }
        None
    }

    fn ui_status_bar(&mut self, ui: &mut Ui<'_>) {
        let theme = ui.theme();
        let status = self.status.clone();
        let error = self.status_is_error;
        let selected = self.selected.len();
        let total = self
            .archive
            .as_ref()
            .map_or(0, |archive| archive.entries.len());
        let job = self
            .job
            .as_ref()
            .map(|job| (job.fraction(), job.processed, job.cancelling));
        ui.container(
            Style::row()
                .w_fill()
                .h(28)
                .px(10)
                .gap(10)
                .items_center()
                .border(1, theme.border)
                .bg(theme.surface),
        )
        .children(|ui| {
            let color = if error {
                theme.danger
            } else {
                theme.muted_foreground
            };
            ui.text(status)
                .text_sm()
                .text_color(color)
                .truncate()
                .w_fill();
            if let Some((fraction, processed, cancelling)) = job {
                let text = if cancelling {
                    t!("status-cancelling").to_string()
                } else if let Some(fraction) = fraction {
                    format!("{:.0}%", fraction * 100.0)
                } else {
                    format_bytes(processed)
                };
                ui.progress(fraction.unwrap_or(0.0)).w(140);
                ui.text(text).text_sm().muted();
            }
            if self.archive.is_some() {
                ui.text(t!("selection-summary", total = total, selected = selected).to_string())
                    .text_sm()
                    .muted();
            }
        });
    }

    fn ui_drop_hint(&mut self, ui: &mut Ui<'_>) {
        if !ui.files_hovering() {
            return;
        }
        let message = if self.compress_dialog.is_some() {
            t!("drop-hint-files")
        } else if self.archive.is_some() {
            t!("drop-hint-archive")
        } else {
            t!("drop-hint")
        };
        let theme = ui.theme();
        let panel = Style::column()
            .p(24)
            .gap(8)
            .center()
            .bg(theme.surface)
            .rounded(theme.radius_lg)
            .border(1, theme.accent)
            .shadow(24, 8, theme.shadow);
        ui.overlay(Place::Center).children(|ui| {
            ui.container(panel).children(|ui| {
                ui.icon(IconName::Download)
                    .size(28)
                    .text_color(theme.accent);
                ui.text(message).font_medium();
            });
        });
    }

    fn run_browser_action(&mut self, action: BrowserAction, ui: &mut Ui<'_>) {
        match action {
            BrowserAction::OpenArchive => self.open_archive_dialog(ui),
            BrowserAction::NewArchive => self.open_compress_dialog(ui, Vec::new()),
            BrowserAction::OpenEntry => self.open_selected(ui),
            BrowserAction::Extract => self.open_extract_dialog(ui),
            BrowserAction::ExtractHere => self.quick_extract(ui, false),
            BrowserAction::ExtractHereSmart => self.quick_extract(ui, true),
            BrowserAction::ExtractNamedFolder => self.quick_extract_named(ui),
            BrowserAction::Test => self.start_test(ui),
            BrowserAction::OpenLocation => self.open_archive_location(),
            BrowserAction::CopyNames => self.copy_names(ui),
            BrowserAction::Refresh => self.reload_archive(ui),
            BrowserAction::FocusFilter => self.focus_filter = true,
            BrowserAction::CloseArchive => self.close_archive(),
            BrowserAction::OpenSettings => self.open_settings(ui),
            BrowserAction::SelectAll => self.select_all(ui),
            BrowserAction::ToggleFolderPane => {
                self.settings.ui.show_folder_pane = !self.settings.ui.show_folder_pane;
                self.save_settings(ui);
            }
            BrowserAction::ToggleArchivePath => {
                self.settings.ui.show_archive_path = !self.settings.ui.show_archive_path;
                self.save_settings(ui);
            }
            BrowserAction::ToggleCompact => {
                self.settings.ui.compact_layout = !self.settings.ui.compact_layout;
                self.save_settings(ui);
            }
            BrowserAction::About => {
                self.about_open = true;
                self.dialogs.about_open = false;
            }
            BrowserAction::Quit => {
                if self.job.is_some() {
                    self.confirm_quit = true;
                    self.dialogs.quit_open = false;
                } else {
                    self.save_geometry();
                    ui.quit();
                }
            }
        }
    }
}

fn menu_trigger<'a>(
    ui: &mut Ui<'a>,
    label: impl std::fmt::Display,
    children: impl FnOnce(&mut Ui<'a>),
) {
    let trigger = ui.button(label).ghost().small().response();
    ui.dropdown_menu(&trigger).children(children);
}

fn toolbar_button(
    ui: &mut Ui<'_>,
    label: impl std::fmt::Display,
    icon: IconName,
    enabled: bool,
    primary: bool,
) -> bool {
    let button = ui.button(label).icon(icon).small();
    let button = if primary && enabled {
        button.primary()
    } else {
        button.ghost()
    };
    button.disabled(!enabled).clicked()
}

fn toolbar_icon_button(ui: &mut Ui<'_>, tooltip: String, icon: IconName, enabled: bool) -> bool {
    let button = ui
        .button(tooltip.clone())
        .icon(icon)
        .small()
        .ghost()
        .icon_only()
        .tooltip(tooltip);
    button.disabled(!enabled).response().clicked()
}

#[derive(Clone, Copy)]
enum WindowButtonKind {
    Normal,
    Close,
}

/// A client-side title bar button. Drawing it as a canvas lets the close button
/// use the danger color on hover without changing the app's button variants.
fn window_button(ui: &mut Ui<'_>, icon: IconName, kind: WindowButtonKind, tooltip: String) -> bool {
    const WIDTH: f32 = 42.0;
    const HEIGHT: f32 = 35.0;
    let response = ui.canvas(WIDTH, HEIGHT).paint(|painter| {
        let state = painter.response();
        let theme = painter.theme();
        let (background, foreground) = match kind {
            WindowButtonKind::Close if state.pressed() => {
                (Some(theme.danger_active), theme.danger_foreground)
            }
            WindowButtonKind::Close if state.hovered() => {
                (Some(theme.danger), theme.danger_foreground)
            }
            _ if state.pressed() => (
                Some(theme.muted.mix(theme.foreground, 0.12)),
                theme.foreground,
            ),
            _ if state.hovered() => (Some(theme.muted), theme.foreground),
            _ => (None, theme.foreground),
        };
        if let Some(background) = background {
            painter.rect(cpui::Rect::new(0.0, 0.0, WIDTH, HEIGHT), background);
        }
        let side = 14.0;
        painter.icon(
            icon,
            cpui::Rect::new((WIDTH - side) / 2.0, (HEIGHT - side) / 2.0, side, side),
            foreground,
        );
    });
    ui.tooltip(&response, tooltip);
    response.clicked()
}

fn render_folder_children(
    tree: &mut TreeUi<'_, '_, String>,
    folders: &BTreeMap<String, Vec<String>>,
    parent: &str,
    navigate: &mut Option<String>,
) {
    let Some(children) = folders.get(parent) else {
        return;
    };
    for child in children {
        let label = child.rsplit('/').next().unwrap_or(child).to_owned();
        let has_children = folders.contains_key(child);
        let item = tree.item(child.clone(), label).icon(IconName::Folder);
        let response = if has_children {
            item.children(|tree| render_folder_children(tree, folders, child, navigate))
        } else {
            item.show()
        };
        if response.changed() || response.submitted() {
            *navigate = Some(child.clone());
        }
    }
}

fn visible_rows(
    archive: &LoadedArchive,
    prefix: &str,
    filter: &str,
    sort: Option<Sort>,
) -> Vec<EntryRow> {
    let prefix_with_separator = (!prefix.is_empty()).then(|| format!("{prefix}/"));
    let mut directories = BTreeMap::new();
    let mut files = Vec::new();
    for entry in &archive.entries {
        let name = entry.name.as_str();
        let Some(remainder) = prefix_with_separator
            .as_deref()
            .map_or(Some(name), |prefix| name.strip_prefix(prefix))
        else {
            continue;
        };
        if remainder.is_empty() {
            continue;
        }
        let component = remainder.split('/').next().unwrap_or_default();
        let full = if prefix.is_empty() {
            component.to_owned()
        } else {
            format!("{prefix}/{component}")
        };
        if remainder.contains('/') || entry.kind == EntryKind::Directory {
            let slot = directories.entry(full).or_insert(None);
            if entry.kind == EntryKind::Directory {
                *slot = Some(entry);
            }
        } else {
            files.push(EntryRow::from_entry(entry, component.to_owned(), full));
        }
    }
    let filter = filter.trim().to_lowercase();
    let mut rows = directories
        .into_iter()
        .filter_map(|(full, entry)| {
            let name = full.rsplit('/').next().unwrap_or(&full).to_owned();
            if !filter.is_empty() && !name.to_lowercase().contains(&filter) {
                return None;
            }
            Some(EntryRow {
                name,
                full,
                kind: EntryKind::Directory,
                size: None,
                packed: None,
                modified: entry.and_then(|entry| entry.modified),
                encrypted: entry.is_some_and(|entry| entry.encrypted),
            })
        })
        .collect::<Vec<_>>();
    rows.extend(
        files
            .into_iter()
            .filter(|row| filter.is_empty() || row.name.to_lowercase().contains(&filter)),
    );
    rows.sort_by(|left, right| {
        (left.kind != EntryKind::Directory)
            .cmp(&(right.kind != EntryKind::Directory))
            .then_with(|| {
                sort.map_or_else(
                    || compare_names(left, right),
                    |sort| {
                        let ordering = match sort.column {
                            1 => left.size.cmp(&right.size),
                            2 => left.packed.cmp(&right.packed),
                            3 => left.modified.cmp(&right.modified),
                            _ => compare_names(left, right),
                        };
                        sort.order(ordering)
                    },
                )
            })
    });
    rows
}

fn compare_names(left: &EntryRow, right: &EntryRow) -> std::cmp::Ordering {
    left.name
        .to_lowercase()
        .cmp(&right.name.to_lowercase())
        .then_with(|| left.name.cmp(&right.name))
}

/// Returns the archive-relative names visible in the table.
pub(super) fn visible_names(archive: &LoadedArchive, prefix: &str, filter: &str) -> Vec<String> {
    visible_rows(archive, prefix, filter, None)
        .into_iter()
        .map(|row| row.full)
        .collect()
}

impl EntryRow {
    fn from_entry(entry: &ArchiveEntry, name: String, full: String) -> Self {
        Self {
            name,
            full,
            kind: entry.kind,
            size: entry.size,
            packed: entry.packed_size,
            modified: entry.modified,
            encrypted: entry.encrypted,
        }
    }
}

/// Maps the current selection to visible names after a filter change.
impl XApp {
    fn select_visible_after_filter(&mut self) {
        if let Some(archive) = self.archive.as_ref() {
            let visible = visible_names(archive, &self.prefix, &self.filter)
                .into_iter()
                .collect::<BTreeSet<_>>();
            self.selected.retain(|name| visible.contains(name));
        }
    }

    fn i18n_status_ready(&self) -> String {
        t!("status-ready").to_string()
    }
}
