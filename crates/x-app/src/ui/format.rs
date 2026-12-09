//! Presentation helpers for archive entries.

use cpui::{IconName, t};
use x_archive::EntryKind;

pub use crate::display::{format_bytes, format_duration, format_speed, format_timestamp};

/// Returns the localized label for an entry kind.
#[must_use]
pub fn kind_label(kind: EntryKind) -> String {
    match kind {
        EntryKind::Directory => t!("kind-directory").to_string(),
        EntryKind::File => t!("kind-file").to_string(),
        EntryKind::Symlink => t!("kind-symlink").to_string(),
        EntryKind::Hardlink => t!("kind-hardlink").to_string(),
        EntryKind::Special => t!("kind-special").to_string(),
    }
}

/// Returns the type column text: the extension for files, the kind otherwise.
#[must_use]
pub fn type_label(kind: EntryKind, name: &str) -> String {
    if kind == EntryKind::File
        && let Some(extension) = std::path::Path::new(name)
            .extension()
            .and_then(|extension| extension.to_str())
            .filter(|extension| !extension.is_empty())
    {
        return extension.to_ascii_uppercase();
    }
    kind_label(kind)
}

/// Chooses an icon from the entry kind and, for files, the extension.
#[must_use]
pub fn entry_icon(kind: EntryKind, name: &str) -> IconName {
    match kind {
        EntryKind::Directory => IconName::Folder,
        EntryKind::Symlink | EntryKind::Hardlink => IconName::Symlink,
        EntryKind::Special => IconName::Warning,
        EntryKind::File => file_icon(name),
    }
}

fn file_icon(name: &str) -> IconName {
    let extension = std::path::Path::new(name)
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    match extension.as_str() {
        "7z" | "zip" | "rar" | "tar" | "gz" | "bz2" | "xz" | "zst" | "cab" | "iso" | "lzma"
        | "z" | "ar" | "cpio" | "deb" | "rpm" | "wim" => IconName::FileArchive,
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" | "ico" | "tif" | "tiff" => {
            IconName::FileImage
        }
        "mp3" | "flac" | "wav" | "ogg" | "m4a" | "aac" => IconName::FileAudio,
        "mp4" | "mkv" | "mov" | "avi" | "webm" | "wmv" => IconName::FileVideo,
        "md" | "markdown" => IconName::FileMarkdown,
        "json" => IconName::FileJson,
        "toml" | "yaml" | "yml" | "ini" | "conf" | "cfg" => IconName::FileConfig,
        "rs" | "c" | "h" | "cc" | "cpp" | "hpp" | "go" | "py" | "js" | "ts" | "tsx" | "jsx"
        | "java" | "kt" | "sh" | "bash" | "zsh" | "fish" | "lua" | "rb" | "php" | "swift" => {
            IconName::FileCode
        }
        "txt" | "log" | "csv" | "pdf" => IconName::FileText,
        _ => IconName::File,
    }
}

/// Returns the parent prefix of an archive-relative folder.
#[must_use]
pub fn parent_prefix(prefix: &str) -> String {
    prefix
        .rsplit_once('/')
        .map_or_else(String::new, |(parent, _)| parent.to_owned())
}
