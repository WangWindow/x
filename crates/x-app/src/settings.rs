//! Typed TOML preferences for the desktop interface.

use std::env;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;
use x_archive::{ExtractionPolicy, LinkPolicy, MetadataPolicy, ResourceLimits, SpecialFilePolicy};

const SCHEMA_VERSION: u32 = 1;

/// Complete persisted desktop configuration.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct SettingsFile {
    /// Schema version used to validate future migrations.
    pub schema_version: u32,
    /// Presentation preferences.
    pub ui: UiSettings,
    /// Archive creation defaults.
    pub archive: ArchiveSettings,
    /// Extraction behavior.
    pub extraction: ExtractionSettings,
    /// Safety limits and link policy.
    pub security: SecuritySettings,
}

impl Default for SettingsFile {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            ui: UiSettings::default(),
            archive: ArchiveSettings::default(),
            extraction: ExtractionSettings::default(),
            security: SecuritySettings::default(),
        }
    }
}

/// UI presentation preferences.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct UiSettings {
    /// Theme selection.
    pub theme: ThemePreference,
    /// Locale selection.
    pub language: LanguagePreference,
    /// Use shorter archive rows.
    pub compact_layout: bool,
    /// Keep the archive's host path in the breadcrumb.
    pub show_archive_path: bool,
    /// Show the folder tree beside the entry list.
    pub show_folder_pane: bool,
    /// Most recently opened archives, newest first.
    pub recent_archives: Vec<String>,
    /// Normal (unmaximized) window width in logical pixels.
    pub window_width: u32,
    /// Normal (unmaximized) window height in logical pixels.
    pub window_height: u32,
    /// Whether the window was maximized when it last closed.
    pub window_maximized: bool,
}

impl Default for UiSettings {
    fn default() -> Self {
        Self {
            theme: ThemePreference::System,
            language: LanguagePreference::System,
            compact_layout: false,
            show_archive_path: true,
            show_folder_pane: true,
            recent_archives: Vec::new(),
            window_width: 1180,
            window_height: 760,
            window_maximized: false,
        }
    }
}

impl UiSettings {
    /// Returns the saved window size with values clamped to a usable range.
    #[must_use]
    pub fn window_size(&self) -> (u32, u32) {
        (
            self.window_width.clamp(760, 3840),
            self.window_height.clamp(480, 2160),
        )
    }
}

/// Theme selected by the user.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemePreference {
    /// Follow the system appearance.
    #[default]
    System,
    /// Always use the light theme.
    Light,
    /// Always use the dark theme.
    Dark,
}

/// Language selected by the user.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LanguagePreference {
    /// Follow the system locale.
    #[default]
    System,
    /// Use English.
    English,
    /// Use Simplified Chinese.
    ZhCn,
}

impl LanguagePreference {
    /// Returns the matching Fluent language tag, or `None` to follow the system.
    #[must_use]
    pub const fn tag(self) -> Option<&'static str> {
        match self {
            Self::System => None,
            Self::English => Some("en-US"),
            Self::ZhCn => Some("zh-CN"),
        }
    }
}

/// Defaults for archive creation.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct ArchiveSettings {
    /// Handler identifier used when the output extension is not decisive.
    pub default_format: String,
    /// Optional provider compression method.
    pub compression_method: Option<String>,
    /// Compression level from 0 to 9.
    pub compression_level: u8,
    /// Verify the archive after creation.
    pub test_after_create: bool,
}

impl Default for ArchiveSettings {
    fn default() -> Self {
        Self {
            default_format: String::from("zip"),
            compression_method: None,
            compression_level: 5,
            test_after_create: true,
        }
    }
}

/// Extraction preferences.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct ExtractionSettings {
    /// Choose a safe, predictable directory from archive contents.
    pub smart: bool,
    /// Behavior when a destination already exists.
    pub overwrite: OverwriteSetting,
    /// Restore safe timestamps and POSIX modes.
    pub restore_metadata: bool,
    /// Open the destination folder after a successful extraction.
    pub open_after: bool,
    /// Delete the archive after a successful extraction.
    pub delete_after: bool,
}

impl Default for ExtractionSettings {
    fn default() -> Self {
        Self {
            smart: true,
            overwrite: OverwriteSetting::Error,
            restore_metadata: true,
            open_after: false,
            delete_after: false,
        }
    }
}

/// Existing-path behavior during extraction.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum OverwriteSetting {
    /// Stop when a path already exists.
    #[default]
    Error,
    /// Replace regular files and links.
    Replace,
    /// Leave existing paths untouched.
    Skip,
    /// Auto-rename conflicting files and top-level folders with a numbered suffix.
    Rename,
}

/// Extraction safety settings.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct SecuritySettings {
    /// Reject symbolic and hard links.
    pub reject_links: bool,
    /// Maximum number of entries.
    pub max_entries: u64,
    /// Maximum unpacked size of one entry.
    pub max_entry_bytes: u64,
    /// Maximum total unpacked bytes.
    pub max_total_bytes: u64,
    /// Maximum UTF-8 path bytes.
    pub max_path_bytes: u64,
    /// Maximum path depth.
    pub max_depth: u64,
}

impl Default for SecuritySettings {
    fn default() -> Self {
        Self {
            reject_links: true,
            max_entries: 1_000_000,
            max_entry_bytes: 16 * 1024 * 1024 * 1024,
            max_total_bytes: 64 * 1024 * 1024 * 1024,
            max_path_bytes: 16 * 1024,
            max_depth: 1024,
        }
    }
}

impl SettingsFile {
    /// Validates values consumed by the archive library.
    pub fn validate(&self) -> Result<(), SettingsError> {
        if self.schema_version != SCHEMA_VERSION {
            return Err(SettingsError::UnsupportedSchema(self.schema_version));
        }
        if self.archive.compression_level > 9 {
            return Err(SettingsError::InvalidValue(
                "archive.compression_level must be between 0 and 9".to_owned(),
            ));
        }
        if self.archive.default_format.trim().is_empty()
            || self
                .archive
                .default_format
                .chars()
                .any(|character| !character.is_ascii_alphanumeric() && character != '-')
        {
            return Err(SettingsError::InvalidValue(
                "archive.default_format must be a handler identifier".to_owned(),
            ));
        }
        if self.security.max_entries == 0
            || self.security.max_entry_bytes == 0
            || self.security.max_total_bytes == 0
            || self.security.max_path_bytes == 0
            || self.security.max_path_bytes > 16 * 1024
            || self.security.max_depth == 0
        {
            return Err(SettingsError::InvalidValue(
                "security limits must be positive and max_path_bytes must not exceed 16384"
                    .to_owned(),
            ));
        }
        Ok(())
    }

    /// Converts the settings into core resource limits.
    #[must_use]
    pub fn resource_limits(&self) -> ResourceLimits {
        ResourceLimits {
            max_entries: self.security.max_entries,
            max_entry_bytes: self.security.max_entry_bytes,
            max_total_bytes: self.security.max_total_bytes,
            max_path_bytes: self.security.max_path_bytes as usize,
            max_depth: self.security.max_depth as usize,
        }
    }

    /// Converts the settings into the core extraction policy.
    #[must_use]
    pub fn extraction_policy(&self) -> ExtractionPolicy {
        ExtractionPolicy {
            links: if self.security.reject_links {
                LinkPolicy::Reject
            } else {
                LinkPolicy::Preserve
            },
            special_files: SpecialFilePolicy::Reject,
            metadata: if self.extraction.restore_metadata {
                MetadataPolicy::RestoreSafe
            } else {
                MetadataPolicy::Ignore
            },
        }
    }
}

/// Failure while reading or writing settings.
#[derive(Debug, Error)]
pub enum SettingsError {
    /// The settings file could not be read or written.
    #[error("settings I/O error: {0}")]
    Io(#[from] io::Error),
    /// The TOML document was invalid.
    #[error("settings parse error: {0}")]
    Parse(#[from] toml::de::Error),
    /// The settings value could not be serialized.
    #[error("settings serialization error: {0}")]
    Serialize(#[from] toml::ser::Error),
    /// A future schema was encountered.
    #[error("unsupported settings schema version: {0}")]
    UnsupportedSchema(u32),
    /// A setting violates its documented range.
    #[error("invalid settings value: {0}")]
    InvalidValue(String),
}

/// Returns the x configuration directory used for settings and logs.
pub(crate) fn settings_directory() -> Option<PathBuf> {
    let root = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
    Some(root.join("x"))
}

/// Loads desktop settings and returns the path for future saves.
pub fn load_user_settings() -> (SettingsFile, Option<PathBuf>) {
    let Some(directory) = settings_directory() else {
        return (SettingsFile::default(), None);
    };
    let path = directory.join("settings.toml");
    let root = directory.parent().unwrap_or_else(|| Path::new("."));
    let settings = match load_settings(&path) {
        Ok(settings) => settings,
        Err(SettingsError::Io(error)) if error.kind() == io::ErrorKind::NotFound => {
            ["zipnu", "xit", "pulpa", "pulp"]
                .into_iter()
                .find_map(|name| load_settings(&root.join(name).join("settings.toml")).ok())
                .unwrap_or_default()
        }
        Err(_) => SettingsFile::default(),
    };
    (settings, Some(path))
}

fn load_settings(path: &Path) -> Result<SettingsFile, SettingsError> {
    let contents = fs::read_to_string(path)?;
    let settings = toml::from_str::<SettingsFile>(&contents)?;
    settings.validate()?;
    Ok(settings)
}

/// Writes settings through a same-directory temporary file and rename.
pub fn save_settings_atomic(path: &Path, settings: &SettingsFile) -> Result<(), SettingsError> {
    settings.validate()?;
    let contents = toml::to_string_pretty(settings)?;
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    for sequence in 0..1024_u32 {
        let temporary = parent.join(format!(
            ".settings.toml-{}-{sequence}.tmp",
            std::process::id()
        ));
        let mut file = match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
        {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error.into()),
        };
        let result = (|| -> Result<(), SettingsError> {
            file.write_all(contents.as_bytes())?;
            file.flush()?;
            file.sync_all()?;
            fs::rename(&temporary, path)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        return result;
    }
    Err(SettingsError::Io(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "could not allocate a settings temporary file",
    )))
}

#[cfg(test)]
mod tests {
    use super::{SettingsFile, load_settings, save_settings_atomic};

    #[test]
    fn defaults_round_trip_through_toml() {
        let root = std::env::temp_dir().join(format!("x-settings-{}", std::process::id()));
        let path = root.join("settings.toml");
        std::fs::create_dir_all(&root).expect("test directory should be created");
        let original = SettingsFile::default();
        save_settings_atomic(&path, &original).expect("settings should save");
        assert_eq!(
            load_settings(&path).expect("settings should load"),
            original
        );
        std::fs::remove_dir_all(root).expect("test directory should be removed");
    }
}
