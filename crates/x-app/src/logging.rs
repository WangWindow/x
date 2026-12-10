//! Small file-backed diagnostic log for troubleshooting and bug reports.
//!
//! The log lives beside the settings file and is append-only and bounded: once
//! the next line would exceed [`MAX_LOG_BYTES`], the current file is truncated
//! before the line is written.

use std::env;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

/// Maximum size of the active log before old contents are cleared.
pub const MAX_LOG_BYTES: u64 = 2 * 1024 * 1024;
const MAX_LINE_BYTES: usize = 16 * 1024;
const LOG_FILE_NAME: &str = "x.log";

static LOGGER: OnceLock<Mutex<Logger>> = OnceLock::new();

/// Severity of one log record.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Level {
    /// A failed operation or unexpected state.
    Error,
    /// A recoverable problem.
    Warn,
    /// A normal lifecycle or operation event.
    Info,
    /// Detailed diagnostics, enabled with `X_LOG_LEVEL=debug`.
    Debug,
    /// Disable all log output.
    Off,
}

impl Level {
    fn label(self) -> &'static str {
        match self {
            Self::Error => "ERROR",
            Self::Warn => "WARN",
            Self::Info => "INFO",
            Self::Debug => "DEBUG",
            Self::Off => "OFF",
        }
    }

    fn from_env() -> Self {
        match env::var("X_LOG_LEVEL")
            .unwrap_or_default()
            .to_ascii_lowercase()
            .as_str()
        {
            "debug" => Self::Debug,
            "warn" | "warning" => Self::Warn,
            "error" => Self::Error,
            "off" | "none" => Self::Off,
            _ => Self::Info,
        }
    }
}

struct Logger {
    file: File,
    path: PathBuf,
    level: Level,
}

impl Logger {
    fn open_at(path: &Path, level: Level) -> io::Result<Self> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut options = OpenOptions::new();
        options.create(true).append(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let file = options.open(path)?;
        let mut logger = Self {
            file,
            path: path.to_owned(),
            level,
        };
        if logger.size()? > MAX_LOG_BYTES {
            logger.clear()?;
        }
        Ok(logger)
    }

    fn size(&self) -> io::Result<u64> {
        self.file.metadata().map(|metadata| metadata.len())
    }

    fn clear(&mut self) -> io::Result<()> {
        self.file.set_len(0)?;
        self.file.flush()
    }

    fn write(&mut self, level: Level, arguments: fmt::Arguments<'_>) {
        if self.level == Level::Off || level > self.level {
            return;
        }
        let mut message = arguments.to_string();
        message = message.replace('\r', "\\r").replace('\n', "\\n");
        if message.len() > MAX_LINE_BYTES {
            let mut end = MAX_LINE_BYTES;
            while !message.is_char_boundary(end) {
                end -= 1;
            }
            message.truncate(end);
            message.push('…');
        }
        let line = format!("{} {:<5} {}\n", timestamp(), level.label(), message);
        let size = self.size().unwrap_or(0);
        if size.saturating_add(line.len() as u64) > MAX_LOG_BYTES {
            if self.clear().is_err() {
                return;
            }
            let marker = format!(
                "{} INFO  log cleared after reaching {} bytes\n",
                timestamp(),
                MAX_LOG_BYTES
            );
            let _ = self.file.write_all(marker.as_bytes());
        }
        let _ = self.file.write_all(line.as_bytes());
        let _ = self.file.flush();
    }
}

/// Initializes the process log and installs a panic hook.
///
/// Returns the active log path, or `None` when no writable state directory is
/// available. Calling this more than once is harmless.
#[must_use]
pub fn init() -> Option<PathBuf> {
    if LOGGER.get().is_some() {
        return path();
    }
    let path = log_path()?;
    let logger = Logger::open_at(&path, Level::from_env()).ok()?;
    LOGGER.set(Mutex::new(logger)).ok()?;
    install_panic_hook();
    info(format_args!(
        "x {} started: pid={} {} {}",
        env!("CARGO_PKG_VERSION"),
        std::process::id(),
        env::consts::OS,
        env::consts::ARCH
    ));
    Some(path)
}

/// Returns the active log path, which is stored beside the settings file.
#[must_use]
pub fn path() -> Option<PathBuf> {
    LOGGER
        .get()
        .and_then(|logger| logger.lock().ok().map(|logger| logger.path.clone()))
}

/// Writes one informational record.
pub fn info(arguments: fmt::Arguments<'_>) {
    write(Level::Info, arguments);
}

/// Writes one warning.
pub fn warn(arguments: fmt::Arguments<'_>) {
    write(Level::Warn, arguments);
}

/// Writes one error.
pub fn error(arguments: fmt::Arguments<'_>) {
    write(Level::Error, arguments);
}

/// Writes one debug record when `X_LOG_LEVEL=debug`.
pub fn debug(arguments: fmt::Arguments<'_>) {
    write(Level::Debug, arguments);
}

fn write(level: Level, arguments: fmt::Arguments<'_>) {
    let Some(logger) = LOGGER.get() else {
        return;
    };
    let Ok(mut logger) = logger.lock() else {
        return;
    };
    logger.write(level, arguments);
}

fn log_path() -> Option<PathBuf> {
    crate::settings::settings_directory().map(|directory| directory.join(LOG_FILE_NAME))
}

fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        let message = panic
            .payload()
            .downcast_ref::<&str>()
            .map(|message| (*message).to_owned())
            .or_else(|| panic.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| String::from("non-string panic payload"));
        let location = panic
            .location()
            .map_or_else(|| String::from("unknown location"), ToString::to_string);
        error(format_args!("panic at {location}: {message}"));
        previous(panic);
    }));
}

fn timestamp() -> String {
    let duration = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let seconds = duration.as_secs() as i64;
    let days = seconds.div_euclid(86_400);
    let seconds_of_day = seconds.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    let hour = seconds_of_day / 3_600;
    let minute = (seconds_of_day % 3_600) / 60;
    let second = seconds_of_day % 60;
    let millis = duration.subsec_millis();
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{millis:03}Z")
}

// Converts days since 1970-01-01 to a Gregorian date (Howard Hinnant's
// civil_from_days algorithm).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    (year + i64::from(month <= 2), month as u32, day as u32)
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use super::{Level, Logger, MAX_LINE_BYTES, MAX_LOG_BYTES, civil_from_days};

    fn temp_path(label: &str) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!(
            "x-log-{label}-{}-{}.log",
            std::process::id(),
            label.len()
        ));
        let _ = std::fs::remove_file(&path);
        path
    }

    #[test]
    fn epoch_converts_to_unix_date() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(19_723), (2024, 1, 1));
    }

    #[test]
    fn oversized_log_is_cleared_and_stays_bounded() {
        let path = temp_path("rotation");
        let mut logger = Logger::open_at(&path, Level::Debug).expect("log");
        logger.write(Level::Info, format_args!("old record"));

        let line = "x".repeat(MAX_LINE_BYTES);
        for _ in 0..200 {
            logger.write(Level::Info, format_args!("{line}"));
        }

        let mut contents = String::new();
        std::fs::File::open(&path)
            .expect("read log")
            .read_to_string(&mut contents)
            .expect("read log contents");
        assert!(contents.len() as u64 <= MAX_LOG_BYTES);
        assert!(!contents.contains("old record"));
        assert!(contents.contains("log cleared after reaching"));

        std::fs::remove_file(path).expect("cleanup");
    }

    #[test]
    fn debug_records_respect_the_level() {
        let path = temp_path("level");
        let mut logger = Logger::open_at(&path, Level::Info).expect("log");
        logger.write(Level::Debug, format_args!("hidden"));
        logger.write(Level::Info, format_args!("visible"));

        let contents = std::fs::read_to_string(&path).expect("read log");
        assert!(!contents.contains("hidden"));
        assert!(contents.contains("visible"));

        std::fs::remove_file(path).expect("cleanup");
    }
}
