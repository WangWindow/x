use std::sync::Mutex;

use crate::{CompressionMethod, EngineInfo, FormatDescriptor};

mod callbacks;
mod decoder;
mod encoder;
mod error;
mod ffi;
mod loader;
mod metadata;
mod streams;
mod temp;

pub use error::Format7zError;

/// A Format7zF-backed archive engine.
pub struct ArchiveEngine {
    runtime: Mutex<loader::NativeRuntime>,
    info: EngineInfo,
    formats: Vec<FormatDescriptor>,
    methods: Vec<CompressionMethod>,
}

fn codec_threads(
    descriptor: &FormatDescriptor,
    context: &crate::OperationContext,
) -> ffi::Format7zThreads {
    // Only these embedded handlers implement both mt and memuse.
    if !matches!(descriptor.id.as_str(), "7z" | "zip" | "xz" | "bzip2") {
        return ffi::Format7zThreads::default();
    }
    let budget = context.thread_budget();
    ffi::Format7zThreads {
        count: budget.threads(),
        memory_bytes: budget.memory_bytes().unwrap_or_default(),
    }
}
