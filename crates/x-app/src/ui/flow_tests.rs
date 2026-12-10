//! End-to-end interactions driven through CPUI's accessibility tree.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use cpui::accesskit::Role;
use cpui::{Context, Offscreen, Theme};
use x_archive::{
    ArchiveFormatId, CancellationToken, CreateOptions, NoPasswordProvider, NoopProgressReporter,
    Password,
};

use super::archive::{self, ProgressSink};
use super::{XApp, i18n};
use crate::settings::{LanguagePreference, SettingsFile};

static NEXT: AtomicU64 = AtomicU64::new(0);
// The embedded Format7zF engine is exercised by one job at a time in the app.
// Serialize UI flow tests so parallel test threads do not share its native state.
static FLOW_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn flow_lock() -> std::sync::MutexGuard<'static, ()> {
    FLOW_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn temp_root(label: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "x-flow-{label}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("test directory");
    root
}

fn settings() -> SettingsFile {
    let mut settings = SettingsFile::default();
    settings.ui.language = LanguagePreference::English;
    settings.ui.show_archive_path = false;
    settings
}

fn setup_app(initial: Option<PathBuf>) -> XApp {
    i18n::install(LanguagePreference::English);
    XApp::new(settings(), None, initial)
}

fn target() -> (Context, Offscreen) {
    let theme = Theme {
        motion: 0.0,
        ..Theme::light()
    };
    (
        Context::new(theme),
        Offscreen::new(1180.0, 760.0, 1.0).expect("offscreen target"),
    )
}

fn button_at(context: &Context, label: &str) -> Option<(f32, f32)> {
    let nodes = context.accessibility().nodes;
    let node = nodes
        .iter()
        .rev()
        .find(|(_, node)| {
            matches!(node.role(), Role::Button | Role::MenuItem) && node.label() == Some(label)
        })?
        .1
        .clone();
    let bounds = node.bounds()?;
    Some((
        ((bounds.x0 + bounds.x1) / 2.0) as f32,
        ((bounds.y0 + bounds.y1) / 2.0) as f32,
    ))
}

fn click(context: &mut Context, target: &mut Offscreen, app: &mut XApp, label: &str) {
    let (x, y) = button_at(context, label).unwrap_or_else(|| panic!("no button {label}"));
    context.input.pointer = Some((x, y));
    (context.input.pressed, context.input.down) = (true, true);
    context.frame(target, app);
    (
        context.input.pressed,
        context.input.released,
        context.input.down,
    ) = (false, true, false);
    context.frame(target, app);
    context.input.released = false;
}

fn wait_until(
    context: &mut Context,
    target: &mut Offscreen,
    app: &mut XApp,
    label: &str,
    done: impl Fn(&XApp) -> bool,
) {
    for _ in 0..600 {
        target.invalidate();
        context.frame(target, app);
        if done(app) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("timed out waiting for {label}");
}

fn write_tree(root: &Path) {
    std::fs::create_dir_all(root.join("docs")).expect("docs");
    std::fs::write(root.join("hello.txt"), b"hello x\n").expect("file");
    std::fs::write(root.join("docs/guide.md"), b"# Guide\n").expect("file");
}

fn create_archive(root: &Path, password: Option<&str>) -> PathBuf {
    let source = root.join("source");
    write_tree(&source);
    let archive_path = root.join("sample.7z");
    let progress: ProgressSink = Arc::new(NoopProgressReporter);
    let options = CreateOptions {
        password: password.map(Password::new),
        header_encryption: password.is_some(),
        ..CreateOptions::default()
    };
    let settings = settings();
    let archive_options = archive::create_options(&settings, progress, CancellationToken::new());
    archive::create_archive(
        vec![source],
        archive_path.clone(),
        ArchiveFormatId::new("7z"),
        options,
        false,
        &archive_options,
    )
    .expect("archive should be created");
    archive_path
}

#[test]
fn extract_dialog_runs_a_job_and_writes_files() {
    let _guard = flow_lock();
    let root = temp_root("extract");
    let archive_path = create_archive(&root, None);
    let loaded = {
        let progress: ProgressSink = Arc::new(NoopProgressReporter);
        let settings = settings();
        let options = archive::options(
            &settings,
            progress,
            CancellationToken::new(),
            Arc::new(NoPasswordProvider),
        );
        archive::load_archive(archive_path, &options).expect("archive should load")
    };
    let (mut context, mut target) = target();
    let mut app = setup_app(None);
    app.archive = Some(loaded);
    app.expanded.insert(String::new());
    app.started = true;
    context.frame(&mut target, &mut app);
    context.frame(&mut target, &mut app);

    click(&mut context, &mut target, &mut app, "Extract");
    context.frame(&mut target, &mut app);
    assert!(app.extract_dialog.is_some(), "extract dialog should open");

    let destination = root.join("out");
    {
        let dialog = app.extract_dialog.as_mut().expect("dialog");
        dialog.destination = destination.display().to_string();
        dialog.smart = false;
    }
    context.frame(&mut target, &mut app);
    click(&mut context, &mut target, &mut app, "Extract");
    wait_until(&mut context, &mut target, &mut app, "extraction", |app| {
        app.job.is_none()
    });

    assert_eq!(
        std::fs::read_to_string(destination.join("source/hello.txt")).expect("extracted file"),
        "hello x\n"
    );
    assert!(app.status.contains("Extraction complete"), "{}", app.status);
    std::fs::remove_dir_all(root).expect("cleanup");
}

#[test]
fn extract_dialog_renames_a_conflicting_root() {
    let _guard = flow_lock();
    let root = temp_root("extract-rename");
    let archive_path = create_archive(&root, None);
    let loaded = {
        let progress: ProgressSink = Arc::new(NoopProgressReporter);
        let settings = settings();
        let options = archive::options(
            &settings,
            progress,
            CancellationToken::new(),
            Arc::new(NoPasswordProvider),
        );
        archive::load_archive(archive_path, &options).expect("archive should load")
    };
    let (mut context, mut target) = target();
    let mut app = setup_app(None);
    app.archive = Some(loaded);
    app.expanded.insert(String::new());
    app.started = true;
    context.frame(&mut target, &mut app);
    context.frame(&mut target, &mut app);

    let destination = root.join("out");
    for attempt in 0..2 {
        click(&mut context, &mut target, &mut app, "Extract");
        context.frame(&mut target, &mut app);
        {
            let dialog = app.extract_dialog.as_mut().expect("extract dialog");
            dialog.destination = destination.display().to_string();
            dialog.smart = true;
            dialog.overwrite = crate::settings::OverwriteSetting::Rename;
            dialog.open_after = attempt == 1;
        }
        context.frame(&mut target, &mut app);
        click(&mut context, &mut target, &mut app, "Extract");
        if attempt == 1 {
            let job = app.job.as_mut().expect("second extraction");
            assert_eq!(job.open_after, Some(destination.join("source_1")));
            job.open_after = None;
        }
        wait_until(&mut context, &mut target, &mut app, "extraction", |app| {
            app.job.is_none()
        });
    }

    assert_eq!(
        std::fs::read_to_string(destination.join("source/hello.txt")).expect("first extraction"),
        "hello x\n"
    );
    assert_eq!(
        std::fs::read_to_string(destination.join("source_1/hello.txt"))
            .expect("renamed extraction"),
        "hello x\n"
    );
    std::fs::remove_dir_all(root).expect("cleanup");
}

#[test]
fn compress_dialog_creates_an_archive() {
    let _guard = flow_lock();
    let root = temp_root("compress");
    let source = root.join("source");
    write_tree(&source);
    let (mut context, mut target) = target();
    let mut app = setup_app(None);
    app.started = true;
    context.frame(&mut target, &mut app);

    click(&mut context, &mut target, &mut app, "New");
    context.frame(&mut target, &mut app);
    assert!(app.compress_dialog.is_some(), "compress dialog should open");

    let output = root.join("created.zip");
    {
        let dialog = app.compress_dialog.as_mut().expect("dialog");
        dialog.sources = vec![source.clone()];
        dialog.output = output.display().to_string();
        dialog.format_index = app
            .formats
            .iter()
            .position(|format| format.id.as_str() == "zip")
            .unwrap_or(0);
        dialog.test_after = false;
    }
    context.frame(&mut target, &mut app);
    click(&mut context, &mut target, &mut app, "Create");
    wait_until(&mut context, &mut target, &mut app, "creation", |app| {
        app.job.is_none()
    });

    assert!(output.is_file(), "archive should exist: {}", app.status);
    assert!(app.status.contains("Archive created"), "{}", app.status);
    std::fs::remove_dir_all(root).expect("cleanup");
}

#[test]
fn dropping_an_archive_opens_it() {
    let _guard = flow_lock();
    let root = temp_root("drop");
    let archive_path = create_archive(&root, None);
    let (mut context, mut target) = target();
    let mut app = setup_app(None);
    app.started = true;
    context.frame(&mut target, &mut app);

    context.input.dropped = vec![archive_path.clone()];
    context.frame(&mut target, &mut app);
    context.input.dropped.clear();
    wait_until(
        &mut context,
        &mut target,
        &mut app,
        "dropped archive",
        |app| app.archive.is_some() && app.job.is_none(),
    );

    let archive = app.archive.as_ref().expect("archive");
    assert_eq!(archive.path, archive_path);
    assert!(
        archive
            .entries
            .iter()
            .any(|entry| entry.name.as_str() == "source/hello.txt")
    );
    std::fs::remove_dir_all(root).expect("cleanup");
}

#[test]
fn extract_here_menu_writes_directly_into_the_archive_folder() {
    let _guard = flow_lock();
    let root = temp_root("extract-here");
    let archive_path = create_archive(&root, None);
    let here = root.join("here");
    std::fs::create_dir_all(&here).expect("destination");
    let copied = here.join("sample.7z");
    std::fs::copy(&archive_path, &copied).expect("copied archive");
    let loaded = {
        let progress: ProgressSink = Arc::new(NoopProgressReporter);
        let settings = settings();
        let options = archive::options(
            &settings,
            progress,
            CancellationToken::new(),
            Arc::new(NoPasswordProvider),
        );
        archive::load_archive(copied, &options).expect("archive should load")
    };
    let (mut context, mut target) = target();
    let mut app = setup_app(None);
    app.archive = Some(loaded);
    app.expanded.insert(String::new());
    app.started = true;
    context.frame(&mut target, &mut app);
    context.frame(&mut target, &mut app);

    click(
        &mut context,
        &mut target,
        &mut app,
        "More extraction options",
    );
    context.frame(&mut target, &mut app);
    click(
        &mut context,
        &mut target,
        &mut app,
        "Extract to Current Folder",
    );
    wait_until(&mut context, &mut target, &mut app, "extraction", |app| {
        app.job.is_none()
    });

    assert_eq!(
        std::fs::read_to_string(here.join("source/hello.txt")).expect("extracted file"),
        "hello x\n"
    );
    assert!(
        !here.join("sample/source/hello.txt").exists(),
        "Extract to Current Folder must not create a smart subfolder"
    );
    std::fs::remove_dir_all(here.join("source")).expect("remove direct extraction");
    click(
        &mut context,
        &mut target,
        &mut app,
        "More extraction options",
    );
    context.frame(&mut target, &mut app);
    click(
        &mut context,
        &mut target,
        &mut app,
        "Extract to \"Archive-Name\" Folder",
    );
    wait_until(&mut context, &mut target, &mut app, "extraction", |app| {
        app.job.is_none()
    });
    assert_eq!(
        std::fs::read_to_string(here.join("sample/source/hello.txt")).expect("named folder file"),
        "hello x\n"
    );
    std::fs::remove_dir_all(root).expect("cleanup");
}

#[test]
fn smart_extract_creates_a_named_folder_for_multiple_roots() {
    let _guard = flow_lock();
    let root = temp_root("extract-smart");
    let source = root.join("source");
    write_tree(&source);
    let archive_path = root.join("sample.7z");
    {
        let progress: ProgressSink = Arc::new(NoopProgressReporter);
        let settings = settings();
        let options = archive::create_options(&settings, progress, CancellationToken::new());
        archive::create_archive(
            vec![source.join("hello.txt"), source.join("docs")],
            archive_path.clone(),
            ArchiveFormatId::new("7z"),
            CreateOptions::default(),
            false,
            &options,
        )
        .expect("archive should be created");
    }
    let here = root.join("here");
    std::fs::create_dir_all(&here).expect("destination");
    let copied = here.join("sample.7z");
    std::fs::copy(&archive_path, &copied).expect("copied archive");
    let loaded = {
        let progress: ProgressSink = Arc::new(NoopProgressReporter);
        let settings = settings();
        let options = archive::options(
            &settings,
            progress,
            CancellationToken::new(),
            Arc::new(NoPasswordProvider),
        );
        archive::load_archive(copied, &options).expect("archive should load")
    };
    let (mut context, mut target) = target();
    let mut app = setup_app(None);
    app.archive = Some(loaded);
    app.expanded.insert(String::new());
    app.started = true;
    context.frame(&mut target, &mut app);
    context.frame(&mut target, &mut app);

    click(
        &mut context,
        &mut target,
        &mut app,
        "More extraction options",
    );
    context.frame(&mut target, &mut app);
    click(&mut context, &mut target, &mut app, "Extract Here (Smart)");
    wait_until(&mut context, &mut target, &mut app, "extraction", |app| {
        app.job.is_none()
    });

    assert_eq!(
        std::fs::read_to_string(here.join("sample/hello.txt")).expect("smart file"),
        "hello x\n"
    );
    assert_eq!(
        std::fs::read_to_string(here.join("sample/docs/guide.md")).expect("smart file"),
        "# Guide\n"
    );
    assert!(
        !here.join("hello.txt").exists(),
        "Smart extraction must use a subfolder for multiple roots"
    );
    std::fs::remove_dir_all(root).expect("cleanup");
}

#[test]
fn compress_dialog_keeps_an_automatic_output_beside_new_sources() {
    let _guard = flow_lock();
    let root = temp_root("compress-path");
    let source = root.join("photos");
    std::fs::create_dir_all(&source).expect("source");
    let app = setup_app(None);

    let mut dialog =
        super::dialogs::CompressDialog::new(&settings(), &app.formats, Vec::new(), root.clone());
    assert_eq!(
        PathBuf::from(&dialog.output),
        root.join("archive.zip"),
        "an empty dialog starts in its fallback folder"
    );

    dialog.add_sources(&app.formats, std::iter::once(source));
    assert_eq!(
        PathBuf::from(&dialog.output),
        root.join("photos.zip"),
        "adding a source moves an untouched output next to it"
    );

    let seven_zip = app
        .formats
        .iter()
        .position(|format| format.id.as_str() == "7z")
        .expect("7z format");
    dialog.format_index = seven_zip;
    dialog.refresh_output(&app.formats);
    assert_eq!(
        PathBuf::from(&dialog.output),
        root.join("photos.7z"),
        "changing format updates an untouched output"
    );

    dialog.output_is_auto = false;
    dialog.output = root.join("custom.zip").display().to_string();
    dialog.add_sources(&app.formats, std::iter::once(root.join("photos")));
    assert_eq!(
        PathBuf::from(&dialog.output),
        root.join("custom.zip"),
        "a manually chosen output stays put"
    );
    std::fs::remove_dir_all(root).expect("cleanup");
}

#[test]
fn dropping_a_folder_opens_the_compress_dialog_next_to_it() {
    let _guard = flow_lock();
    let root = temp_root("drop-folder");
    let source = root.join("photos");
    write_tree(&source);
    let (mut context, mut target) = target();
    let mut app = setup_app(None);
    app.started = true;
    context.frame(&mut target, &mut app);

    context.input.dropped = vec![source];
    context.frame(&mut target, &mut app);
    context.input.dropped.clear();

    let dialog = app
        .compress_dialog
        .as_ref()
        .expect("dropping a folder should open the compress dialog");
    assert_eq!(PathBuf::from(&dialog.output), root.join("photos.zip"));
    std::fs::remove_dir_all(root).expect("cleanup");
}

#[test]
fn smart_extract_opens_the_resolved_destination_folder() {
    let _guard = flow_lock();
    let root = temp_root("extract-open-path");
    let source = root.join("source");
    write_tree(&source);
    let archive_path = root.join("sample.7z");
    {
        let progress: ProgressSink = Arc::new(NoopProgressReporter);
        let settings = settings();
        let options = archive::create_options(&settings, progress, CancellationToken::new());
        archive::create_archive(
            vec![source.join("hello.txt"), source.join("docs")],
            archive_path.clone(),
            ArchiveFormatId::new("7z"),
            CreateOptions::default(),
            false,
            &options,
        )
        .expect("archive should be created");
    }
    let loaded = {
        let progress: ProgressSink = Arc::new(NoopProgressReporter);
        let settings = settings();
        let options = archive::options(
            &settings,
            progress,
            CancellationToken::new(),
            Arc::new(NoPasswordProvider),
        );
        archive::load_archive(archive_path, &options).expect("archive should load")
    };
    let (mut context, mut target) = target();
    let mut app = setup_app(None);
    app.archive = Some(loaded);
    app.expanded.insert(String::new());
    app.started = true;
    context.frame(&mut target, &mut app);
    context.frame(&mut target, &mut app);

    click(&mut context, &mut target, &mut app, "Extract");
    context.frame(&mut target, &mut app);
    let destination = root.join("out");
    {
        let dialog = app.extract_dialog.as_mut().expect("extract dialog");
        dialog.destination = destination.display().to_string();
        dialog.smart = true;
        dialog.open_after = true;
    }
    context.frame(&mut target, &mut app);
    click(&mut context, &mut target, &mut app, "Extract");

    let job = app.job.as_mut().expect("extraction should start");
    assert_eq!(
        job.open_after,
        Some(destination.join("sample")),
        "Open destination must use the smart subfolder, not its parent"
    );
    job.open_after = None;
    job.cancel();
    wait_until(&mut context, &mut target, &mut app, "cancelled", |app| {
        app.job.is_none()
    });
    std::fs::remove_dir_all(root).expect("cleanup");
}

#[test]
fn encrypted_archive_asks_for_the_password_and_opens() {
    let _guard = flow_lock();
    let root = temp_root("password");
    let archive_path = create_archive(&root, Some("secret"));
    let (mut context, mut target) = target();
    let mut app = setup_app(Some(archive_path));
    context.frame(&mut target, &mut app);

    wait_until(
        &mut context,
        &mut target,
        &mut app,
        "password dialog",
        |app| app.pending_password.is_some(),
    );
    context.frame(&mut target, &mut app);
    app.pending_password
        .as_mut()
        .expect("pending password")
        .input = String::from("secret");
    context.frame(&mut target, &mut app);
    click(&mut context, &mut target, &mut app, "Unlock");
    wait_until(
        &mut context,
        &mut target,
        &mut app,
        "archive contents",
        |app| app.archive.is_some() && app.job.is_none(),
    );

    let archive = app.archive.as_ref().expect("archive");
    assert!(
        archive
            .entries
            .iter()
            .any(|entry| entry.name.as_str() == "source/hello.txt")
    );
    std::fs::remove_dir_all(root).expect("cleanup");
}
