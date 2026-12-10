//! A small in-app picker that adds files and folders in one selection.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use super::paths;

/// One visible item in the source picker.
#[derive(Clone, Debug)]
pub struct PickerEntry {
    /// Absolute path of the item.
    pub path: PathBuf,
    /// Display name inside the current folder.
    pub name: String,
    /// Whether the item is a folder.
    pub is_dir: bool,
}

/// State for choosing files and folders together.
pub struct SourcePicker {
    /// Folder currently displayed.
    pub directory: PathBuf,
    /// Editable path shown above the list.
    pub path_input: String,
    /// Visible files and folders.
    pub entries: Vec<PickerEntry>,
    /// Items chosen across folders.
    pub selected: BTreeSet<PathBuf>,
    /// Why the current folder could not be read.
    pub error: Option<String>,
}

impl SourcePicker {
    /// Opens the picker at `directory`, or its parent when given a file.
    #[must_use]
    pub fn new(directory: impl Into<PathBuf>) -> Self {
        let directory = paths::absolute(&directory.into());
        let directory = if directory.is_dir() {
            directory
        } else {
            directory
                .parent()
                .map(paths::absolute)
                .unwrap_or_else(|| paths::absolute(Path::new(".")))
        };
        let mut picker = Self {
            directory: PathBuf::new(),
            path_input: String::new(),
            entries: Vec::new(),
            selected: BTreeSet::new(),
            error: None,
        };
        picker.navigate(directory);
        picker
    }

    /// Reads and displays `directory`.
    pub fn navigate(&mut self, directory: PathBuf) {
        let directory = paths::absolute(&directory);
        let read = std::fs::read_dir(&directory);
        self.directory = directory;
        self.path_input = self.directory.display().to_string();
        self.entries.clear();
        self.error = None;
        match read {
            Ok(entries) => {
                self.entries = entries
                    .filter_map(Result::ok)
                    .filter_map(|entry| {
                        let name = entry.file_name().to_string_lossy().into_owned();
                        let file_type = entry.file_type().ok()?;
                        if !file_type.is_file() && !file_type.is_dir() {
                            return None;
                        }
                        Some(PickerEntry {
                            path: entry.path(),
                            name,
                            is_dir: file_type.is_dir(),
                        })
                    })
                    .collect();
                self.entries.sort_by(|left, right| {
                    right
                        .is_dir
                        .cmp(&left.is_dir)
                        .then_with(|| left.name.to_lowercase().cmp(&right.name.to_lowercase()))
                });
            }
            Err(error) => {
                self.error = Some(error.to_string());
            }
        }
    }

    /// Adds every selected path to the returned list.
    pub fn take_selected(&mut self) -> Vec<PathBuf> {
        std::mem::take(&mut self.selected).into_iter().collect()
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::SourcePicker;

    #[test]
    fn lists_folders_before_files() {
        let root = std::env::temp_dir().join(format!(
            "x-picker-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock after epoch")
                .as_nanos()
        ));
        fs::create_dir_all(root.join("folder")).expect("folder");
        fs::write(root.join("file.txt"), b"x").expect("file");
        fs::write(root.join(".hidden"), b"x").expect("hidden");

        let mut picker = SourcePicker::new(&root);
        let names = picker
            .entries
            .iter()
            .map(|entry| entry.name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(names, ["folder", ".hidden", "file.txt"]);

        picker.selected.insert(picker.entries[0].path.clone());
        assert_eq!(picker.take_selected().len(), 1);
        assert!(picker.selected.is_empty());

        fs::remove_dir_all(root).expect("cleanup");
    }
}
