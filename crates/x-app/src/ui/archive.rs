//! Bridges persisted application settings to the `x-archive` facade.

use std::sync::Arc;

use x_archive::{CancellationToken, NoPasswordProvider, PasswordProvider};

use crate::settings::SettingsFile;

pub use x_archive::{
    ArchiveOptions, ExtractLayout, FormatOption, LoadedArchive, ProgressSink, create_archive,
    creation_formats, extract_archive, load_archive, plan_extract_layout, test_archive,
};

/// Builds operation options from the current application preferences.
#[must_use]
pub fn options(
    settings: &SettingsFile,
    progress: ProgressSink,
    cancellation: CancellationToken,
    password: Arc<dyn PasswordProvider>,
) -> ArchiveOptions {
    ArchiveOptions::default()
        .with_progress(progress)
        .with_cancellation(cancellation)
        .with_password_provider(password)
        .with_limits(settings.resource_limits())
        .with_policy(settings.extraction_policy())
}

/// Builds creation options. Archive passwords are carried by `CreateOptions`,
/// so creation never prompts through the operation context.
#[must_use]
pub fn create_options(
    settings: &SettingsFile,
    progress: ProgressSink,
    cancellation: CancellationToken,
) -> ArchiveOptions {
    options(
        settings,
        progress,
        cancellation,
        Arc::new(NoPasswordProvider),
    )
}
