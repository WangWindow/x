//! Terminal output that tolerates a closed pipe, as with `x list archive | head`.

use std::fmt;
use std::io::{self, Write};

/// Writes one line to standard output, ignoring a closed pipe.
pub fn line(arguments: fmt::Arguments<'_>) {
    let mut stdout = io::stdout().lock();
    let _ = writeln!(stdout, "{arguments}");
}

/// Writes one line to standard error, ignoring a closed pipe.
pub fn error(arguments: fmt::Arguments<'_>) {
    let mut stderr = io::stderr().lock();
    let _ = writeln!(stderr, "{arguments}");
}

pub fn width(stream: &impl std::os::fd::AsFd) -> usize {
    rustix::termios::tcgetwinsize(stream)
        .ok()
        .map(|size| usize::from(size.ws_col))
        .filter(|width| *width > 0)
        .unwrap_or(80)
}

pub fn color_enabled() -> bool {
    std::env::var_os("NO_COLOR").is_none() && std::env::var("TERM").as_deref() != Ok("dumb")
}
