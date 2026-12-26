//! Shared thread selection for packing, unpacking and integrity checks.

use std::num::NonZeroU32;
use x_archive::{ArchiveOptions, ThreadBudget};

#[derive(Debug, Default, clap::Args)]
pub(super) struct Threads {
    /// Share up to N codec threads across archives (default: auto).
    #[arg(short = 'j', long, value_name = "auto|N", value_parser = parse_threads)]
    threads: Option<ThreadBudget>,
}

impl Threads {
    pub(super) fn into_options(self) -> ArchiveOptions {
        ArchiveOptions::for_budget(self.threads.unwrap_or_default())
    }
}

fn parse_threads(value: &str) -> Result<ThreadBudget, String> {
    if value == "auto" {
        return Ok(ThreadBudget::default());
    }
    let threads = value
        .parse::<NonZeroU32>()
        .ok()
        .filter(|n| n.get() <= ThreadBudget::MAX_THREADS)
        .ok_or_else(|| format!("expected auto or 1 through {}", ThreadBudget::MAX_THREADS))?;
    Ok(ThreadBudget::detect(Some(threads)))
}
