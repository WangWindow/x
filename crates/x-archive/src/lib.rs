#![doc = "Archive operations and filesystem adapters for the x applications."]
#![deny(unsafe_code)]

mod filesystem;
mod operations;
mod policy;
mod smart_extract;

pub use filesystem::{
    AtomicFile, FileSystemSink, FileSystemSource, FileVolumeProvider, OverwritePolicy,
    resolve_split_archive_path, validate_output_path,
};
pub use operations::{
    ArchiveOptions, ExtractLayout, FormatOption, LoadedArchive, ProgressSink, build_folder_map,
    create_archive, creation_formats, detect_archive, extract_archive, extract_archive_path,
    load_archive, plan_extract_layout, smart_destination, test_archive, test_archive_path,
};
pub use policy::{ExtractionPolicy, LinkPolicy, MetadataPolicy, SpecialFilePolicy};
pub use smart_extract::{
    CollisionPolicy, ExistingNameSet, ExtractDestination, ExtractPlan, PlannedEntry, PolicyWarning,
    plan_explicit_destination, plan_smart_destination, plan_smart_destination_with_policy,
};

// Re-export the low-level wrapper so applications need one dependency for
// common archive types while advanced users can still depend on `format7z`.
pub use format7z::*;

/// The package name exposed by the library.
pub const PACKAGE_NAME: &str = env!("CARGO_PKG_NAME");

#[cfg(test)]
mod tests {
    use super::PACKAGE_NAME;

    #[test]
    fn exposes_the_library_package_name() {
        assert_eq!(PACKAGE_NAME, "x-archive");
    }
}
