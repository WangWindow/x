//! A single stderr progress line, scoped to one command including final publication.

use crate::{display::format_bytes, output};
use std::io::{self, IsTerminal, Write};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use x_archive::{ArchiveOptions, ArchiveResult, OperationKind, ProgressEvent};

#[derive(Debug, clap::Args)]
pub(super) struct Progress {
    /// Show progress on stderr.
    #[arg(long, value_name = "MODE", value_enum, default_value = "auto")]
    progress: Mode,
}

#[derive(Debug, Clone, Copy, clap::ValueEnum)]
enum Mode {
    Auto,
    Always,
    Never,
}

impl Progress {
    pub(super) fn enabled(&self) -> bool {
        match self.progress {
            Mode::Auto => io::stderr().is_terminal(),
            Mode::Always => true,
            Mode::Never => false,
        }
    }

    pub(super) fn run<T>(
        &self,
        label: &'static str,
        total: Option<u64>,
        options: ArchiveOptions,
        work: impl FnOnce(&ArchiveOptions) -> ArchiveResult<T>,
    ) -> ArchiveResult<T> {
        if !self.enabled() {
            return work(&options);
        }
        let display = Arc::new(Mutex::new(Display::new(label, total)));
        let sink = Arc::clone(&display);
        let options = options.with_progress(Arc::new(move |event| {
            if let Ok(mut display) = sink.lock() {
                display.update(event);
            }
        }));
        let result = work(&options);
        if let Ok(mut display) = display.lock() {
            display.finish(result.is_ok());
        }
        result
    }
}

/// The same terminal line as a single operation, counting completed archives.
pub(super) struct BatchProgress(Mutex<Display>);

impl BatchProgress {
    pub(super) fn new(total: usize) -> Self {
        let mut display = Display::new("Unpacking", Some(total as u64));
        display.archives = true;
        Self(Mutex::new(display))
    }

    pub(super) fn advance(&self) {
        if let Ok(mut display) = self.0.lock() {
            display.processed += 1;
            if Some(display.processed) != display.total
                && display
                    .last_draw
                    .is_none_or(|last| last.elapsed() >= Duration::from_millis(80))
            {
                display.draw(false);
            }
        }
    }

    pub(super) fn finish(self, success: bool) {
        if let Ok(mut display) = self.0.into_inner() {
            display.finish(success);
        }
    }
}

struct Display {
    label: &'static str,
    total: Option<u64>,
    processed: u64,
    started: Instant,
    last_draw: Option<Instant>,
    verifying: bool,
    archives: bool,
    terminal: bool,
    previous_width: usize,
}

impl Display {
    fn new(label: &'static str, total: Option<u64>) -> Self {
        Self {
            label,
            total,
            processed: 0,
            started: Instant::now(),
            last_draw: None,
            verifying: false,
            archives: false,
            terminal: io::stderr().is_terminal(),
            previous_width: 0,
        }
    }

    fn update(&mut self, event: ProgressEvent) {
        match event {
            ProgressEvent::Started {
                operation: OperationKind::Test,
                ..
            } => {
                self.verifying = true;
                self.draw(false);
            }
            ProgressEvent::Started {
                operation,
                total_bytes,
            } => {
                self.total = total_bytes.or(self.total);
                // The decoder can ask for a password before the first write.
                if operation == OperationKind::Create {
                    self.draw(false);
                }
            }
            ProgressEvent::Bytes { processed, .. } if !self.verifying => {
                // Some decoders buffer a full block before the first write.
                // Count that time toward the first progress refresh.
                let previous = self.last_draw.unwrap_or(self.started);
                if self.last_draw.is_none() {
                    self.draw(false);
                }
                self.processed = self.processed.max(processed);
                let interval = if self.terminal { 80 } else { 500 };
                if previous.elapsed() >= Duration::from_millis(interval) {
                    self.draw(false);
                }
            }
            // The final short block may have been coalesced. Trust the report
            // for the byte count, but wait for publication before showing 100%.
            ProgressEvent::Finished(report) => match report.operation {
                Some(OperationKind::Create) => self.processed = report.bytes_read,
                Some(OperationKind::Extract) => self.processed = report.bytes_written,
                _ => {}
            },
            _ => {}
        }
    }

    fn finish(&mut self, success: bool) {
        if success {
            self.verifying = false;
            self.draw(true);
        }
        if self.terminal && self.previous_width > 0 {
            let mut stderr = io::stderr().lock();
            if !success {
                let _ = write!(stderr, "\r{:width$}\r", "", width = self.previous_width);
            } else {
                let _ = writeln!(stderr);
            }
            let _ = stderr.flush();
        }
    }

    fn draw(&mut self, done: bool) {
        let width = if self.terminal {
            output::width(&io::stderr()).saturating_sub(1)
        } else {
            48
        };
        let line = self.line(done, width);
        let mut stderr = io::stderr().lock();
        if self.terminal {
            let _ = write!(
                stderr,
                "\r{line:<pad$.width$}",
                pad = self.previous_width.min(width)
            );
            self.previous_width = line.chars().count().min(width);
        } else {
            let _ = writeln!(stderr, "{line}");
        }
        let _ = stderr.flush();
        self.last_draw = Some(Instant::now());
    }

    fn line(&self, done: bool, width: usize) -> String {
        let percent = if done {
            Some(100)
        } else {
            self.total
                .filter(|&n| n != 0)
                .map(|n| ((u128::from(self.processed) * 100 / u128::from(n)).min(99)) as usize)
        };
        let mut line = self.label.to_owned();
        if let Some(percent) = percent {
            if width >= 62 {
                let filled = percent * 20 / 100;
                line.push_str(&format!(
                    "  [{}{}]",
                    "█".repeat(filled),
                    "░".repeat(20 - filled)
                ));
            }
            line.push_str(&format!(" {percent:>3}%"));
        }
        if self.verifying {
            line.push_str("  Verifying");
            return line;
        }
        if self.archives {
            line.push_str(&format!(
                "  {}/{} archives",
                self.processed,
                self.total.unwrap_or_default()
            ));
            return line;
        }
        let mut size = format_bytes(self.processed);
        if let Some(total) = self.total.filter(|&size| size != 0)
            && !done
        {
            size.push_str(&format!(" / {}", format_bytes(total)));
        }
        if line.chars().count() + size.len() + 2 <= width {
            line.push_str("  ");
            line.push_str(&size);
        }
        let elapsed = self.started.elapsed().as_secs_f64();
        if elapsed >= 0.5 && self.processed > 0 {
            let speed = format!(
                "  {}/s",
                format_bytes((self.processed as f64 / elapsed) as u64)
            );
            if line.chars().count() + speed.len() <= width {
                line.push_str(&speed);
            }
        }
        line
    }
}

#[cfg(test)]
mod tests {
    use super::Display;

    #[test]
    fn only_success_can_show_a_full_bar() {
        let mut progress = Display::new("Packing", Some(u64::MAX));
        progress.processed = u64::MAX / 2 + 1;
        assert!(progress.line(false, 80).contains("50%"));
        assert!(!progress.line(false, 34).contains('█'));
        progress.processed = u64::MAX;
        assert!(progress.line(false, 80).contains("99%"));
        assert!(progress.line(true, 80).contains("100%"));
    }

    #[test]
    fn unknown_or_zero_size_has_no_estimated_percentage() {
        for total in [None, Some(0)] {
            let mut progress = Display::new("Unpacking", total);
            progress.processed = 4096;
            let line = progress.line(false, 80);
            assert!(line.contains("4.0 KiB"));
            assert!(!line.contains('%'));
        }
    }
}
