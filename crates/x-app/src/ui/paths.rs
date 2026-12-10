//! Absolute paths, user-entered path expansion, and archive output defaults.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// Returns the user's home directory from the environment, if set.
#[must_use]
pub fn home_directory() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|home| !home.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("USERPROFILE")
                .filter(|home| !home.is_empty())
                .map(PathBuf::from)
        })
}

/// Makes `path` absolute without resolving symbolic links.
#[must_use]
pub fn absolute(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_owned())
}

/// Expands a leading `~` and makes a user-entered path absolute.
#[must_use]
pub fn input(value: &str) -> PathBuf {
    let value = value.trim();
    let expanded = if value == "~" {
        home_directory().unwrap_or_else(|| PathBuf::from(value))
    } else if let Some(rest) = value.strip_prefix("~/") {
        home_directory().map_or_else(|| PathBuf::from(value), |home| home.join(rest))
    } else {
        PathBuf::from(value)
    };
    absolute(&expanded)
}

/// Returns the folder holding an archive, even when the archive path is relative.
#[must_use]
pub fn archive_folder(archive: &Path) -> PathBuf {
    archive
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map_or_else(|| absolute(Path::new(".")), absolute)
}

/// Returns an absolute default output next to the first source.
#[must_use]
pub fn default_archive_path(
    sources: &[PathBuf],
    extension: &str,
    fallback_directory: &Path,
) -> PathBuf {
    let Some(first) = sources.first() else {
        return absolute(fallback_directory).join(format!("archive.{extension}"));
    };
    let first = absolute(first);
    let parent = first
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map_or_else(|| absolute(fallback_directory), Path::to_owned);
    parent.join(format!("{}.{extension}", source_stem(&first)))
}

/// Returns `path`, or the first numbered variant that does not exist or name a source.
#[must_use]
pub fn unique_archive_path(path: PathBuf, sources: &[PathBuf]) -> PathBuf {
    let sources = sources
        .iter()
        .map(|source| absolute(source))
        .collect::<Vec<_>>();
    if is_free(&path, &sources) {
        return path;
    }
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map_or_else(|| absolute(Path::new(".")), Path::to_owned);
    let stem = path
        .file_stem()
        .and_then(OsStr::to_str)
        .filter(|stem| !stem.is_empty())
        .unwrap_or("archive");
    let extension = path.extension().and_then(OsStr::to_str).unwrap_or("");
    for index in 2..10_000 {
        let name = if extension.is_empty() {
            format!("{stem} ({index})")
        } else {
            format!("{stem} ({index}).{extension}")
        };
        let candidate = parent.join(name);
        if is_free(&candidate, &sources) {
            return candidate;
        }
    }
    path
}

fn is_free(path: &Path, sources: &[PathBuf]) -> bool {
    !path.exists() && !sources.iter().any(|source| source == path)
}

fn source_stem(path: &Path) -> String {
    let name = if path.is_dir() {
        path.file_name()
    } else {
        path.file_stem()
    };
    name.and_then(OsStr::to_str)
        .filter(|stem| !stem.is_empty())
        .unwrap_or("archive")
        .to_owned()
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::{absolute, archive_folder, default_archive_path, input, unique_archive_path};

    fn temp_root(label: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "x-paths-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock after epoch")
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).expect("test root");
        root
    }

    #[test]
    fn relative_inputs_become_absolute() {
        let cwd = std::env::current_dir().expect("current directory");
        assert_eq!(input("."), absolute(&cwd));
        assert_eq!(input("out"), cwd.join("out"));
    }

    #[test]
    fn archive_folder_handles_a_bare_file_name() {
        let cwd = absolute(Path::new("."));
        assert_eq!(archive_folder(Path::new("sample.7z")), cwd);
    }

    #[test]
    fn default_output_uses_the_first_source_and_its_folder() {
        let root = temp_root("default");
        let source = root.join("photos");
        std::fs::create_dir_all(&source).expect("source");
        let fallback = root.join("fallback");
        assert_eq!(
            default_archive_path(std::slice::from_ref(&source), "zip", &fallback),
            root.join("photos.zip")
        );
        assert_eq!(
            default_archive_path(&[], "7z", &fallback),
            fallback.join("archive.7z")
        );
        std::fs::remove_dir_all(root).expect("cleanup");
    }

    #[test]
    fn an_automatic_output_avoids_existing_files_and_sources() {
        let root = temp_root("unique");
        let source = root.join("archive.zip");
        std::fs::write(&source, b"source").expect("source file");
        assert_eq!(
            unique_archive_path(root.join("archive.zip"), std::slice::from_ref(&source)),
            root.join("archive (2).zip")
        );
        std::fs::write(root.join("archive (2).zip"), b"existing").expect("existing output");
        assert_eq!(
            unique_archive_path(root.join("archive.zip"), std::slice::from_ref(&source)),
            root.join("archive (3).zip")
        );
        std::fs::remove_dir_all(root).expect("cleanup");
    }
}
