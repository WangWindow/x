//! Run independent archive operations within one CPU and memory budget.

use super::{progress::BatchProgress, read::ReadSettings};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::thread;
use x_archive::{ArchiveError, ArchiveOptions, ArchiveResult};

pub(super) fn unique(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    if paths.len() < 2 {
        return paths;
    }
    let mut seen = HashSet::new();
    paths
        .into_iter()
        .map(x_archive::resolve_split_archive_path)
        .filter(|path| seen.insert(path.canonicalize().unwrap_or_else(|_| path.clone())))
        .collect()
}

pub(super) fn run<T>(
    paths: Vec<PathBuf>,
    settings: ReadSettings,
    progress: bool,
    prepare: impl Fn(&Path) -> ArchiveResult<T> + Sync,
    process: impl Fn(&Path, T, ArchiveOptions) -> ArchiveResult<String> + Sync,
) -> ArchiveResult<()> {
    if let [path] = paths.as_slice() {
        out!(
            "{}",
            process(path, prepare(path)?, settings.for_archive(path))?
        );
        return Ok(());
    }

    let shares = settings.options.thread_budget.split(paths.len());
    let Some((&first, others)) = shares.split_first() else {
        return Ok(());
    };
    // Reserve output names in input order, then release the queue lock before
    // any archive I/O. Each operation creates an independent native handler.
    let queue = Mutex::new(
        paths
            .iter()
            .enumerate()
            .map(|(i, path)| (i, path, prepare(path))),
    );
    let progress = progress.then(|| BatchProgress::new(paths.len()));
    let results = Mutex::new(Vec::with_capacity(paths.len()));
    let worker = |share| loop {
        let job = queue.lock().expect("archive queue poisoned").next();
        let Some((i, path, prepared)) = job else {
            break;
        };
        let options = settings.for_archive(path).with_thread_budget(share);
        let result = prepared.and_then(|job| process(path, job, options));
        results
            .lock()
            .expect("archive results poisoned")
            .push((i, result));
        if let Some(progress) = &progress {
            progress.advance();
        }
    };
    thread::scope(|scope| {
        for &share in others {
            if thread::Builder::new()
                .spawn_scoped(scope, move || worker(share))
                .is_err()
            {
                break; // The calling thread can finish any remaining work.
            }
        }
        worker(first);
    });

    let mut results = results.into_inner().expect("archive results poisoned");
    results.sort_unstable_by_key(|(i, _)| *i);
    let failures = results.iter().filter(|(_, result)| result.is_err()).count();
    if let Some(progress) = progress {
        progress.finish(failures == 0);
    }
    for (i, result) in results {
        match result {
            Ok(message) => out!("{message}"),
            Err(error) => err!("x: {}: {error}", paths[i].display()),
        }
    }
    if failures != 0 {
        return Err(ArchiveError::DataError(format!(
            "{failures} of {} archives failed",
            paths.len()
        )));
    }
    Ok(())
}
