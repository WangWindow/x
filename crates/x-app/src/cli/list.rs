//! Hierarchical and tabular views of an archive listing.

use super::read::ReadOptions;
use crate::display::{format_bytes, format_timestamp};
use crate::output;
use std::borrow::Cow;
use std::collections::HashMap;
use std::io::{self, BufWriter, IsTerminal, Write};
use std::path::Path;
use x_archive::{ArchiveEntry, ArchiveResult, EntryKind, LoadedArchive};

#[derive(Debug, Default, clap::Args)]
#[group(multiple = false)]
pub(super) struct ListStyle {
    /// Show sizes, modification times and full paths.
    #[arg(short, long)]
    long: bool,
    /// Print one path per line, without headings or counts.
    #[arg(short = '1', long)]
    names_only: bool,
    /// Print the original tab-separated metadata table.
    #[arg(long)]
    tsv: bool,
}

pub(super) fn list_archive(path: &Path, args: ReadOptions, style: ListStyle) -> ArchiveResult<()> {
    let archive = x_archive::load_archive(path.to_owned(), &args.into_options()?)?;
    let stdout = io::stdout();
    let color = stdout.is_terminal() && output::color_enabled();
    let width = output::width(&stdout);
    let mut out = BufWriter::new(stdout.lock());
    match render(&mut out, &archive, &style, color, width).and_then(|()| out.flush()) {
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => return Ok(()),
        result => result?,
    }
    if style.tsv {
        err!("{} entries", archive.entries.len());
    }
    Ok(())
}

fn render(
    out: &mut impl Write,
    archive: &LoadedArchive,
    style: &ListStyle,
    color: bool,
    width: usize,
) -> io::Result<()> {
    if style.names_only {
        for entry in &archive.entries {
            writeln!(out, "{}", entry.name)?;
        }
        return Ok(());
    }
    if style.tsv {
        writeln!(out, "TYPE\tSIZE\tPACKED\tMODIFIED (UTC)\tNAME")?;
        for entry in &archive.entries {
            writeln!(
                out,
                "{:?}\t{}\t{}\t{}\t{}",
                entry.kind,
                size(entry.size),
                size(entry.packed_size),
                modified(entry),
                entry.name
            )?;
        }
        return Ok(());
    }
    if style.long {
        long_listing(out, archive, color, width)?;
    } else {
        tree(out, archive, color)?;
    }

    let dirs: usize = archive.folders.values().map(Vec::len).sum();
    let files = archive
        .entries
        .iter()
        .filter(|e| e.kind != EntryKind::Directory)
        .count();
    write!(
        out,
        "\n{dirs} {}, {files} {}",
        if dirs == 1 {
            "directory"
        } else {
            "directories"
        },
        if files == 1 { "file" } else { "files" }
    )?;
    if let Some(bytes) = archive.unpacked_size() {
        write!(out, ", {} unpacked", format_bytes(bytes))?;
    }
    writeln!(out)
}

// A folder may be implicit in a file path. The library already found and
// deduplicated these folders, so only the file entries need grouping.
fn tree(out: &mut impl Write, archive: &LoadedArchive, color: bool) -> io::Result<()> {
    let mut children: HashMap<&str, Vec<(&str, EntryKind)>> = HashMap::new();
    for (parent, folders) in &archive.folders {
        let items = children.entry(parent).or_default();
        items.extend(
            folders
                .iter()
                .map(|path| (path.as_str(), EntryKind::Directory)),
        );
    }
    for entry in &archive.entries {
        if entry.kind != EntryKind::Directory {
            let name = entry.name.as_str();
            let parent = name.rsplit_once('/').map_or("", |(parent, _)| parent);
            children.entry(parent).or_default().push((name, entry.kind));
        }
    }
    for items in children.values_mut() {
        items.sort_by_key(|&(name, kind)| (kind != EntryKind::Directory, name));
    }
    let root = archive
        .path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy();
    writeln!(out, "{}", safe_name(&root))?;
    // Each iterator retains the remaining siblings at one depth. This keeps
    // even a deeply nested archive off the call stack.
    let mut stack = vec![children.remove("").unwrap_or_default().into_iter()];
    while let Some(level) = stack.last_mut() {
        let Some((path, kind)) = level.next() else {
            stack.pop();
            continue;
        };
        let branch = if level.len() == 0 {
            "└── "
        } else {
            "├── "
        };
        for parent in &stack[..stack.len() - 1] {
            write!(out, "{}", if parent.len() > 0 { "│   " } else { "    " })?;
        }
        let name = path.rsplit('/').next().unwrap_or(path);
        writeln!(out, "{branch}{}", label(name, kind, color))?;
        if kind == EntryKind::Directory
            && let Some(nested) = children.remove(path)
        {
            stack.push(nested.into_iter());
        }
    }
    Ok(())
}

fn long_listing(
    out: &mut impl Write,
    archive: &LoadedArchive,
    color: bool,
    width: usize,
) -> io::Result<()> {
    let show_packed = width >= 80;
    let show_date = width >= 60;
    let mut row = |kind: &str, size: &str, packed: &str, date: &str, name: &str| {
        write!(out, "{kind:<8} {size:>11}  ")?;
        if show_packed {
            write!(out, "{packed:>11}  ")?;
        }
        if show_date {
            write!(out, "{date:<16}  ")?;
        }
        writeln!(out, "{name}")
    };
    row("TYPE", "SIZE", "PACKED", "MODIFIED (UTC)", "NAME")?;
    for entry in &archive.entries {
        let kind = match entry.kind {
            EntryKind::Directory => "dir",
            EntryKind::File => "file",
            EntryKind::Symlink => "symlink",
            EntryKind::Hardlink => "hardlink",
            EntryKind::Special => "special",
        };
        row(
            kind,
            &size(entry.size),
            &size(entry.packed_size),
            &modified(entry),
            &label(entry.name.as_str(), entry.kind, color),
        )?;
    }
    Ok(())
}

fn label(name: &str, kind: EntryKind, color: bool) -> Cow<'_, str> {
    let name = safe_name(name);
    match kind {
        EntryKind::Directory if color => format!("\x1b[1;34m{name}/\x1b[0m").into(),
        EntryKind::Directory => format!("{name}/").into(),
        EntryKind::Symlink | EntryKind::Hardlink => format!("{name}@").into(),
        _ => name,
    }
}

fn safe_name(name: &str) -> Cow<'_, str> {
    if name.contains(char::is_control) {
        name.chars()
            .map(|c| if c.is_control() { '�' } else { c })
            .collect::<String>()
            .into()
    } else {
        name.into()
    }
}

fn size(bytes: Option<u64>) -> String {
    bytes.map_or_else(|| "-".to_owned(), format_bytes)
}

fn modified(entry: &ArchiveEntry) -> String {
    entry
        .modified
        .map_or_else(|| "-".to_owned(), format_timestamp)
}

#[cfg(test)]
mod tests {
    use super::*;
    use x_archive::{EntryId, EntryName, build_folder_map};

    fn sample() -> LoadedArchive {
        let entries = ["a.txt", "docs/嵌套/file 1.txt", "docs/b.txt"]
            .into_iter()
            .enumerate()
            .map(|(index, name)| {
                ArchiveEntry::file(
                    EntryId::new(index as u64),
                    EntryName::parse(name).unwrap(),
                    Some(3),
                )
            })
            .collect::<Vec<_>>();
        LoadedArchive {
            path: "archive.zip".into(),
            folders: build_folder_map(&entries),
            entries,
        }
    }

    #[test]
    fn implicit_folders_are_grouped_and_drawn_once() {
        let mut bytes = Vec::new();
        render(&mut bytes, &sample(), &ListStyle::default(), false, 80).unwrap();
        assert_eq!(
            String::from_utf8(bytes).unwrap(),
            "archive.zip\n├── docs/\n│   ├── 嵌套/\n│   │   └── file 1.txt\n│   └── b.txt\n└── a.txt\n\n2 directories, 3 files, 9 B unpacked\n"
        );
    }

    #[test]
    fn narrow_listings_keep_paths_and_escape_terminal_controls() {
        let mut bytes = Vec::new();
        long_listing(&mut bytes, &sample(), false, 40).unwrap();
        let output = String::from_utf8(bytes).unwrap();
        assert!(output.contains("docs/嵌套/file 1.txt"));
        assert!(!output.contains("PACKED"));
        assert!(!output.contains("MODIFIED"));
        assert_eq!(safe_name("hi\x1b[31m\n"), "hi�[31m�");
    }
}
