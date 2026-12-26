//! Resolve creation options and publish the archive.

use super::{password::PasswordArgs, progress::Progress, require_format, threads::Threads};
use crate::display::format_bytes;
use std::io::{self, IsTerminal};
use std::path::{Path, PathBuf};
use x_archive::{
    ArchiveEngine, ArchiveError, ArchiveFormatId, ArchiveResult, CreateOptions, FormatCapability,
};

#[derive(Debug, clap::Args)]
pub(super) struct PackArgs {
    /// Files or folders to include.
    #[arg(required = true, value_name = "PATH")]
    pub(super) sources: Vec<PathBuf>,
    /// Output file (default: ZIP beside the first source).
    #[arg(short, long, value_name = "FILE")]
    pub(super) output: Option<PathBuf>,
    /// Override the format inferred from the output name.
    #[arg(short, long)]
    pub(super) format: Option<String>,
    /// Compression level, from store to maximum.
    #[arg(short, long, value_name = "0-9", value_parser = clap::value_parser!(u32).range(0..=9))]
    pub(super) level: Option<u32>,
    /// Split ZIP or 7z into parts, e.g. 64K, 100M or 2G.
    #[arg(short = 's', long = "split", alias = "volume-size", value_name = "SIZE", value_parser = parse_volume_size)]
    pub(super) volume_size: Option<u64>,
    /// Verify before saving.
    #[arg(short, long)]
    pub(super) test: bool,
    /// Compression method.
    #[arg(long)]
    method: Option<String>,
    /// Use solid compression.
    #[arg(long)]
    pub(super) solid: bool,
    /// Prompt for a password without echoing it.
    #[arg(short, long, conflicts_with_all = ["password", "password_stdin"])]
    encrypt: bool,
    /// Encrypt file names as well (7z only).
    #[arg(long)]
    encrypt_headers: bool,
    #[command(flatten)]
    pub(super) password: PasswordArgs,
    #[command(flatten)]
    progress: Progress,
    #[command(flatten)]
    threads: Threads,
}

pub(super) fn parse_volume_size(value: &str) -> Result<u64, String> {
    let suffix = value
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(value.len());
    let (digits, unit) = value.split_at(suffix);
    let multiplier = match unit.to_ascii_lowercase().as_str() {
        "" | "b" => 1,
        "k" | "kib" => 1 << 10,
        "m" | "mib" => 1 << 20,
        "g" | "gib" => 1 << 30,
        _ => return Err("use bytes, K, M or G".into()),
    };
    digits
        .parse::<u64>()
        .ok()
        .and_then(|n| n.checked_mul(multiplier))
        .filter(|n| *n > 0)
        .ok_or_else(|| "expected a positive volume size in range".into())
}

pub(super) fn pack_archive(engine: &ArchiveEngine, args: PackArgs) -> ArchiveResult<()> {
    let mut sources = args.sources;
    // Give "." and ".." real root names without following named symbolic links.
    for source in &mut sources {
        if source.file_name().is_none() {
            *source = source.canonicalize()?;
        }
    }
    let create_file = if args.output.is_some() {
        x_archive::create_archive
    } else {
        x_archive::create_new_archive
    };
    let (archive_path, format) = resolve_pack_output(
        engine,
        &sources,
        args.output,
        args.format.as_deref(),
        args.volume_size.is_some(),
    )?;
    let create = CreateOptions {
        compression_method: args.method,
        compression_level: args.level,
        password: args
            .password
            .for_creation(args.encrypt || args.encrypt_headers)?,
        solid: args.solid.then_some(true),
        header_encryption: args.encrypt_headers,
        volume_size: args.volume_size,
    };
    let published = if args.volume_size.is_some() {
        x_archive::first_volume_path(&archive_path)
    } else {
        archive_path.clone()
    };
    let report = args
        .progress
        .run("Packing", None, args.threads.into_options(), |options| {
            create_file(sources, archive_path, format, create, args.test, options)
        })?;
    for warning in &report.warnings {
        err!("warning: {warning}");
    }
    let size = if io::stdout().is_terminal() {
        format_bytes(report.bytes_written)
    } else {
        format!("{} bytes", report.bytes_written)
    };
    out!(
        "packed: {} ({}, {size})",
        published.display(),
        report
            .format
            .unwrap_or_else(|| { ArchiveFormatId::new("unknown") }),
    );
    Ok(())
}

fn resolve_pack_output(
    engine: &ArchiveEngine,
    sources: &[PathBuf],
    output: Option<PathBuf>,
    format_hint: Option<&str>,
    split: bool,
) -> ArchiveResult<(PathBuf, ArchiveFormatId)> {
    let explicit = format_hint
        .map(|value| require_creation_format(engine, value))
        .transpose()?;
    if let Some(mut path) = output {
        let format = if let Some(format) = explicit {
            path.set_extension(format_extension(engine, &format)?);
            format
        } else if path.extension().is_some() {
            x_archive::creation_format_for_path(engine, &path)?
        } else {
            path.set_extension("zip");
            require_creation_format(engine, "zip")?
        };
        return Ok((path, format));
    }

    let format = explicit.unwrap_or(require_creation_format(engine, "zip")?);
    let extension = format_extension(engine, &format)?;
    Ok((default_pack_path(sources, &extension, split)?, format))
}

pub(super) fn default_pack_path(
    sources: &[PathBuf],
    extension: &str,
    split: bool,
) -> ArchiveResult<PathBuf> {
    let first = sources
        .first()
        .map_or_else(|| Path::new("."), PathBuf::as_path);
    let parent = first
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let stem = if first.is_dir() {
        first.file_name()
    } else {
        first.file_stem()
    }
    .and_then(|stem| stem.to_str())
    .filter(|stem| !stem.is_empty())
    .unwrap_or("archive");
    for index in 0..10_000 {
        let path = if index == 0 {
            parent.join(format!("{stem}.{extension}"))
        } else {
            parent.join(format!("{stem}_{index}.{extension}"))
        };
        if path.try_exists()? || path.is_symlink() || sources.contains(&path) {
            continue;
        }
        if split && x_archive::first_volume_path(&path).try_exists()? {
            continue;
        }
        return Ok(path);
    }
    Err(ArchiveError::invalid_input(
        "no free archive name, specify --output",
    ))
}

fn format_extension(engine: &ArchiveEngine, format: &ArchiveFormatId) -> ArchiveResult<String> {
    engine
        .formats()
        .iter()
        .find(|descriptor| &descriptor.id == format)
        .and_then(|descriptor| descriptor.extensions.first())
        .cloned()
        .ok_or_else(|| {
            ArchiveError::UnsupportedFormat(format!("no filename extension for format {format}"))
        })
}

fn require_creation_format(engine: &ArchiveEngine, value: &str) -> ArchiveResult<ArchiveFormatId> {
    let format = require_format(engine, value)?;
    if engine
        .formats()
        .iter()
        .any(|descriptor| descriptor.id == format && descriptor.supports(FormatCapability::Create))
    {
        Ok(format)
    } else {
        Err(ArchiveError::UnsupportedFormat(format!(
            "{value} cannot create archives"
        )))
    }
}
