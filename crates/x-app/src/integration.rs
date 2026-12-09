//! Linux desktop integration: file manager registration, opening paths and
//! per-archive preview directories.

use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use cpui::Bitmap;

/// Archive MIME types handled by the desktop entry.
pub const ARCHIVE_MIME_TYPES: &[&str] = &[
    "application/zip",
    "application/x-7z-compressed",
    "application/x-rar",
    "application/vnd.rar",
    "application/x-tar",
    "application/gzip",
    "application/x-bzip2",
    "application/x-xz",
    "application/zstd",
    "application/x-cab",
    "application/x-iso9660-image",
    "application/x-deb",
    "application/x-rpm",
    "application/x-lzma",
    "application/x-compress",
    "application/x-cpio",
    "application/x-wim",
    "application/x-archive",
];

const DESKTOP_FILE_NAME: &str = "x.desktop";
const ICON_FILE_NAME: &str = "x.svg";
const ICON_SVG: &str = include_str!("../../../assets/x.svg");
const ICON_PNG: &[u8] = include_bytes!("../../../assets/x.png");

/// Returns the bitmap used as the window icon.
#[must_use]
pub fn window_icon() -> Option<Bitmap> {
    Bitmap::from_png(ICON_PNG).ok()
}

/// Opens a file or directory with the desktop's default application.
///
/// # Errors
///
/// Returns an error when no launcher can be started.
pub fn open_path(path: &Path) -> io::Result<()> {
    let path = absolute(path);
    spawn("xdg-open", &[&path])
}

/// Opens the directory that contains `path`, selecting it in the file manager
/// when the desktop supports `org.freedesktop.FileManager1`.
///
/// # Errors
///
/// Returns an error when neither the file manager interface nor a folder
/// launcher can be started.
pub fn open_containing_folder(path: &Path) -> io::Result<()> {
    let absolute = absolute(path);
    if show_in_file_manager(&absolute) {
        return Ok(());
    }
    let target = if absolute.is_dir() {
        absolute.as_path()
    } else {
        absolute
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
    };
    open_path(target)
}

fn show_in_file_manager(path: &Path) -> bool {
    let Some(uri) = file_uri(path) else {
        return false;
    };
    Command::new("gdbus")
        .args([
            "call",
            "--session",
            "--dest",
            "org.freedesktop.FileManager1",
            "--object-path",
            "/org/freedesktop/FileManager1",
            "--method",
            "org.freedesktop.FileManager1.ShowItems",
        ])
        .arg(format!("['{uri}']"))
        .arg("")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

fn file_uri(path: &Path) -> Option<String> {
    let path = path.to_str()?;
    let mut uri = String::from("file://");
    for byte in path.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' | b':' => {
                uri.push(char::from(byte));
            }
            _ => uri.push_str(&format!("%{byte:02X}")),
        }
    }
    Some(uri)
}

/// Returns the cache directory used when previewing a single archive entry.
#[must_use]
pub fn preview_directory(archive: &Path) -> PathBuf {
    let base = cache_home()
        .unwrap_or_else(std::env::temp_dir)
        .join("x")
        .join("preview");
    preview_directory_in(&base, archive)
}

fn preview_directory_in(base: &Path, archive: &Path) -> PathBuf {
    let mut hasher = DefaultHasher::new();
    archive.hash(&mut hasher);
    let stem = archive.file_stem().map_or_else(
        || String::from("archive"),
        |stem| stem.to_string_lossy().into_owned(),
    );
    let stem = stem.chars().take(40).collect::<String>();
    base.join(format!("{stem}-{:016x}", hasher.finish()))
}

/// Returns whether a desktop entry for the current build is installed.
#[must_use]
pub fn file_manager_integration_installed() -> bool {
    data_home()
        .map(|data| data.join("applications").join(DESKTOP_FILE_NAME).is_file())
        .unwrap_or(false)
}

/// Installs a desktop entry, icon, and archive MIME associations for the
/// running executable.
///
/// # Errors
///
/// Returns an error when the data directory cannot be written.
pub fn install_file_manager_integration() -> Result<PathBuf, String> {
    let data = data_home().ok_or_else(|| {
        String::from("could not determine the XDG data directory (set HOME or XDG_DATA_HOME)")
    })?;
    let executable =
        std::env::current_exe().map_err(|error| format!("could not locate x: {error}"))?;
    let desktop = install_files(&data, &executable)
        .map_err(|error| format!("could not install the desktop entry: {error}"))?;
    refresh_desktop_database(&data);
    register_archive_mime_types();
    Ok(desktop)
}

/// Removes the desktop entry and icon installed by
/// [`install_file_manager_integration`].
///
/// # Errors
///
/// Returns an error when the files cannot be removed.
pub fn remove_file_manager_integration() -> Result<(), String> {
    let data = data_home().ok_or_else(|| {
        String::from("could not determine the XDG data directory (set HOME or XDG_DATA_HOME)")
    })?;
    remove_files(&data).map_err(|error| format!("could not remove the desktop entry: {error}"))?;
    refresh_desktop_database(&data);
    Ok(())
}

fn install_files(data: &Path, executable: &Path) -> io::Result<PathBuf> {
    let applications = data.join("applications");
    let icons = data.join("icons/hicolor/scalable/apps");
    fs::create_dir_all(&applications)?;
    fs::create_dir_all(&icons)?;
    fs::write(icons.join(ICON_FILE_NAME), ICON_SVG)?;
    let desktop = applications.join(DESKTOP_FILE_NAME);
    fs::write(&desktop, desktop_entry(executable))?;
    Ok(desktop)
}

fn remove_files(data: &Path) -> io::Result<()> {
    let desktop = data.join("applications").join(DESKTOP_FILE_NAME);
    let icon = data
        .join("icons/hicolor/scalable/apps")
        .join(ICON_FILE_NAME);
    remove_if_exists(&desktop)?;
    remove_if_exists(&icon)
}

fn remove_if_exists(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

fn refresh_desktop_database(data: &Path) {
    let applications = data.join("applications");
    let _ = Command::new("update-desktop-database")
        .arg(applications)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let icons = data.join("icons/hicolor");
    let _ = Command::new("gtk-update-icon-cache")
        .args(["-f", "-t"])
        .arg(icons)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

fn register_archive_mime_types() {
    for mime in ARCHIVE_MIME_TYPES {
        let _ = Command::new("xdg-mime")
            .args(["default", DESKTOP_FILE_NAME, mime])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

fn desktop_entry(executable: &Path) -> String {
    let mime_types = ARCHIVE_MIME_TYPES.join(";");
    let exec = quote_exec_arg(executable);
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=x\n\
         GenericName=Archive Manager\n\
         Comment=Open, create, and extract archives\n\
         Exec={exec} %f\n\
         TryExec={}\n\
         Icon=x\n\
         Terminal=false\n\
         Categories=Utility;Archiving;\n\
         Keywords=archive;zip;7z;rar;tar;compress;extract;\n\
         MimeType={mime_types};\n\
         StartupWMClass=x\n\
         Actions=ExtractHere;ExtractSmart;\n\
         \n\
         [Desktop Action ExtractHere]\n\
         Name=Extract to Current Folder\n\
         Exec={exec} extract --here %f\n\
         \n\
         [Desktop Action ExtractSmart]\n\
         Name=Extract Here (Smart)\n\
         Exec={exec} extract --here --smart %f\n",
        executable.display()
    )
}

fn quote_exec_arg(path: &Path) -> String {
    let escaped = path
        .to_string_lossy()
        .replace('%', "%%")
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('`', "\\`")
        .replace('$', "\\$");
    format!("\"{escaped}\"")
}

fn data_home() -> Option<PathBuf> {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
}

fn cache_home() -> Option<PathBuf> {
    std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))
}

fn absolute(path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_owned()
    } else {
        std::path::absolute(path).unwrap_or_else(|_| path.to_owned())
    }
}

fn spawn(program: &str, arguments: &[&Path]) -> io::Result<()> {
    Command::new(program)
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::{
        ARCHIVE_MIME_TYPES, desktop_entry, file_uri, install_files, preview_directory_in,
        remove_files,
    };

    fn temp_root(label: &str) -> std::path::PathBuf {
        let root =
            std::env::temp_dir().join(format!("x-integration-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("test directory");
        root
    }

    #[test]
    fn desktop_entry_registers_archive_types() {
        let entry = desktop_entry(std::path::Path::new("/opt/x/bin/x"));
        assert!(entry.contains("Exec=\"/opt/x/bin/x\" %f"));
        assert!(entry.contains("Actions=ExtractHere;ExtractSmart;"));
        assert!(entry.contains("Exec=\"/opt/x/bin/x\" extract --here %f"));
        assert!(entry.contains("Exec=\"/opt/x/bin/x\" extract --here --smart %f"));
        assert!(entry.contains("Icon=x"));
        for mime in ARCHIVE_MIME_TYPES {
            assert!(entry.contains(mime), "missing {mime}");
        }
    }

    #[test]
    fn desktop_files_can_be_installed_and_removed() {
        let root = temp_root("desktop");
        let executable = std::path::Path::new("/usr/bin/x");
        let desktop = install_files(&root, executable).expect("desktop entry");
        assert!(desktop.is_file());
        assert!(root.join("icons/hicolor/scalable/apps/x.svg").is_file());
        let contents = std::fs::read_to_string(&desktop).expect("desktop entry");
        assert!(contents.contains("Name=x"));
        remove_files(&root).expect("remove files");
        assert!(!desktop.exists());
        std::fs::remove_dir_all(root).expect("cleanup");
    }

    #[test]
    #[ignore = "writes a desktop entry into XDG_DATA_HOME; run with temporary XDG paths"]
    fn installs_into_the_configured_data_directory() {
        let desktop = super::install_file_manager_integration().expect("desktop integration");
        assert!(desktop.is_file());
        let data = std::env::var_os("XDG_DATA_HOME").expect("XDG_DATA_HOME");
        assert!(desktop.starts_with(data));
        let contents = std::fs::read_to_string(&desktop).expect("desktop entry");
        assert!(contents.contains("Name=x"));
        super::remove_file_manager_integration().expect("remove integration");
        assert!(!desktop.exists());
    }

    #[test]
    fn generated_desktop_entry_passes_desktop_file_validation() {
        let root = temp_root("validate");
        let desktop = root.join("x.desktop");
        let executable = std::path::Path::new("/tmp/x test/100% x");
        std::fs::write(&desktop, desktop_entry(executable)).expect("desktop entry");
        let Ok(output) = std::process::Command::new("desktop-file-validate")
            .arg(&desktop)
            .output()
        else {
            std::fs::remove_dir_all(root).expect("cleanup");
            return;
        };
        assert!(
            output.status.success(),
            "status={:?} stdout={} stderr={}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        std::fs::remove_dir_all(root).expect("cleanup");
    }

    #[test]
    fn preview_directories_are_stable_and_distinct() {
        let base = std::path::Path::new("/tmp/x-preview");
        let one = std::path::Path::new("/data/one.zip");
        let two = std::path::Path::new("/data/two.zip");
        assert_eq!(
            preview_directory_in(base, one),
            preview_directory_in(base, one)
        );
        assert_ne!(
            preview_directory_in(base, one),
            preview_directory_in(base, two)
        );
        assert!(preview_directory_in(base, one).starts_with(base));
    }

    #[test]
    fn packaged_desktop_entry_matches_the_supported_archive_types() {
        let entry = include_str!("../../../packaging/linux/x.desktop");
        for mime in ARCHIVE_MIME_TYPES {
            assert!(
                entry.contains(mime),
                "packaged desktop entry is missing {mime}"
            );
        }
        assert!(entry.contains("Actions=ExtractHere;ExtractSmart;"));
        assert!(entry.contains("Exec=x extract --here %f"));
        assert!(entry.contains("Exec=x extract --here --smart %f"));
    }

    #[test]
    fn file_uris_escape_spaces_and_non_ascii_paths() {
        assert_eq!(
            file_uri(std::path::Path::new("/tmp/a b/é.zip")).as_deref(),
            Some("file:///tmp/a%20b/%C3%A9.zip")
        );
    }

    #[test]
    fn window_icon_decodes() {
        assert!(super::window_icon().is_some());
    }
}
