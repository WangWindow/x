//! A per-operation CPU and memory budget shared by archive workers and codecs.

use std::fs;
use std::num::NonZeroU32;
use std::path::{Component, Path};
use std::thread;

// Leave room for buffers, file lists and the rest of the system. The SDK can
// reduce parallelism further using the actual compression method and dictionary.
const BYTES_PER_THREAD: u64 = 64 << 20;
const BYTES_PER_ARCHIVE: u64 = 256 << 20;

/// Parallelism hints for the embedded codecs, not a hard memory allocation limit.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ThreadBudget {
    threads: u32,
    memory: Option<u64>,
}

impl Default for ThreadBudget {
    fn default() -> Self {
        Self::detect(None)
    }
}

impl ThreadBudget {
    /// Maximum requested parallelism, including concurrent archives.
    pub const MAX_THREADS: u32 = 256;

    /// Uses the process's available CPUs unless a thread count is supplied.
    /// Both modes account for available memory at the start of the operation.
    #[must_use]
    pub fn detect(requested: Option<NonZeroU32>) -> Self {
        let threads = requested.map_or_else(
            || thread::available_parallelism().map_or(1, |n| n.get() as u32),
            NonZeroU32::get,
        );
        Self::from_resources(threads, available_memory())
    }

    fn from_resources(threads: u32, available: Option<u64>) -> Self {
        let memory = available.map(|bytes| (bytes / 2).max(1));
        let mut threads = threads.clamp(1, Self::MAX_THREADS);
        if let Some(bytes) = memory {
            threads = u64::from(threads).min(bytes / BYTES_PER_THREAD).max(1) as u32;
        }
        Self { threads, memory }
    }

    /// The maximum number of codec workers requested for one operation.
    #[must_use]
    pub fn threads(self) -> u32 {
        self.threads
    }

    /// Memory hint in bytes, if available.
    #[must_use]
    pub fn memory_bytes(self) -> Option<u64> {
        self.memory
    }

    /// Divides the budget among concurrent archives. Each share can be reused
    /// when its worker finishes one archive and starts the next.
    #[must_use]
    pub fn split(self, archives: usize) -> Vec<Self> {
        let mut workers = archives.min(self.threads as usize) as u32;
        if let Some(bytes) = self.memory {
            workers = u64::from(workers).min((bytes / BYTES_PER_ARCHIVE).max(1)) as u32;
        }
        (0..workers)
            .map(|index| Self {
                threads: self.threads / workers + u32::from(index < self.threads % workers),
                memory: self.memory.map(|bytes| bytes / u64::from(workers)),
            })
            .collect()
    }
}

fn available_memory() -> Option<u64> {
    let host = fs::read_to_string("/proc/meminfo").ok().and_then(|info| {
        let line = info
            .lines()
            .find_map(|line| line.strip_prefix("MemAvailable:"))?;
        line.split_whitespace()
            .next()?
            .parse::<u64>()
            .ok()?
            .checked_mul(1024)
    });
    let groups = fs::read_to_string("/proc/self/cgroup").unwrap_or_default();
    let cgroup = cgroup_memory(Path::new("/sys/fs/cgroup"), &groups);
    host.into_iter().chain(cgroup).min()
}

fn cgroup_memory(root: &Path, groups: &str) -> Option<u64> {
    let group = groups
        .lines()
        .find_map(|line| line.strip_prefix("0::/"))
        .unwrap_or("");
    let group = Path::new(group);
    let dir = if group
        .components()
        .all(|part| matches!(part, Component::Normal(_)))
    {
        root.join(group)
    } else {
        root.to_owned()
    };
    // A parent slice may impose a tighter cgroup v2 limit than the leaf.
    dir.ancestors()
        .take_while(|path| path.starts_with(root))
        .filter_map(cgroup_remaining)
        .min()
}

fn cgroup_remaining(dir: &Path) -> Option<u64> {
    let read = |name| {
        fs::read_to_string(dir.join(name))
            .ok()?
            .trim()
            .parse::<u64>()
            .ok()
    };
    Some(read("memory.max")?.saturating_sub(read("memory.current")?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handles_unknown_and_low_memory() {
        assert_eq!(ThreadBudget::from_resources(8, None).threads(), 8);
        assert_eq!(ThreadBudget::from_resources(8, Some(0)).threads(), 1);
        assert_eq!(
            ThreadBudget::from_resources(8, Some(512 << 20)).threads(),
            4
        );
        assert_eq!(ThreadBudget::from_resources(1, Some(8 << 30)).threads(), 1);
    }

    #[test]
    fn shares_the_budget_across_archives() {
        let total = ThreadBudget::from_resources(12, Some(2 << 30));
        let shares = total.split(20);
        assert_eq!(shares.len(), 4);
        assert!(
            shares
                .iter()
                .all(|share| share.threads() == 3 && share.memory_bytes() == Some(256 << 20))
        );
        assert_eq!(total.split(1), [total]);
        assert!(total.split(0).is_empty());
        let shares = ThreadBudget::from_resources(5, None).split(3);
        assert_eq!(
            shares
                .into_iter()
                .map(ThreadBudget::threads)
                .collect::<Vec<_>>(),
            [2, 2, 1]
        );
        assert_eq!(ThreadBudget::from_resources(2, None).split(5).len(), 2);
    }

    #[test]
    fn considers_ancestor_limits_and_saturates_at_zero() {
        let root = std::env::temp_dir().join(format!("x-cgroup-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let group = root.join("user");
        fs::create_dir(&group).unwrap();
        fs::write(root.join("memory.max"), "1000\n").unwrap();
        fs::write(root.join("memory.current"), "800\n").unwrap();
        fs::write(group.join("memory.max"), "max\n").unwrap();
        let groups = "0::/user\n";
        assert_eq!(cgroup_memory(&root, groups), Some(200));
        fs::write(group.join("memory.max"), "500\n").unwrap();
        fs::write(group.join("memory.current"), "600\n").unwrap();
        assert_eq!(cgroup_memory(&root, groups), Some(0));
        fs::remove_dir_all(root).unwrap();
    }
}
