# Using x

`x` opens the archive browser when run without arguments. Giving it an archive
extracts that archive in the terminal; use `--mode gui` to open it in the
browser instead:

```bash
x                         # open the archive browser
x backup.7z               # extract with smart layout
x backup.7z -o out        # extract into out
x --mode gui backup.7z    # open the archive in the browser
x -- -backup.7z           # extract a path that starts with a dash
```

The desktop interface includes a folder tree, a sortable multi-select entry
table, extraction and compression dialogs, cancellable progress, password
prompts, recent archives, and English or Simplified Chinese text.

## Drag and drop

Drop an archive onto the window to open it. Drop files or folders to start a new
archive, or drop them into the compress dialog to add them to the source list.
Dropping several archives opens the first one; archives are opened one at a
time.

File drops require an X11 window. The window library used by the desktop
interface does not receive dropped files on native Wayland, so start x through
XWayland when the compositor bridges drag and drop between Wayland and X11
applications:

```bash
WINIT_UNIX_BACKEND=x11 x
```

Double-click a file entry, or select it and press Enter, to extract that entry to
`$XDG_CACHE_HOME/x/preview` and open it with the default application. The table's
context menu can extract, copy full names, and open the archive location.

## Extraction and compression paths

Both dialogs show absolute paths. A leading `~` and relative paths are accepted
and expanded when the dialog opens or the operation starts.

The extract dialog applies smart extraction to the chosen destination and shows
the folder that will actually receive the files. **Open the destination when
finished** opens that resolved folder, including a subfolder added by smart
extraction.

Choose **Auto-rename** under **If the destination already exists** to keep
existing data. A top-level folder `xxx` is written as
`xxx_1` (then `xxx_2`, and so on), and a conflicting file keeps its extension:
`report.txt` becomes `report_1.txt`. The resolved path preview updates before
extraction starts.

A new archive starts beside its first source and follows the source list until
you edit the archive path. Changing the format updates the extension, and an
automatic name avoids replacing the source or an existing archive.

## Keyboard shortcuts

The shortcuts follow Bandizip:

| Action | Shortcut |
| --- | --- |
| Open archive | `Ctrl+O` |
| New archive | `Ctrl+N` |
| Extract file | `Ctrl+E` |
| Extract to current folder | `Ctrl+Shift+C` |
| Extract here (smart) | `Ctrl+Shift+S` |
| Test archive | `Ctrl+T` |
| Close archive | `F4` |
| Find files | `Ctrl+F` |
| Select all | `Ctrl+A` |
| Open selected entry | `Enter` |
| Up one folder | `Backspace` |
| Reload | `F5` |
| Settings | `Ctrl+,` |
| Open archive location | `Ctrl+Shift+O` |

The Extract toolbar button opens the dialog. Its arrow provides:

- **Extract to Current Folder**: write directly into the archive's folder.
- **Extract Here (Smart)**: create a safe subfolder only when needed.
- **Extract to "Archive-Name" Folder**: always create a folder named after the
  archive.

The same actions are in the File menu and the table's context menu. Use
**Extract File…** when you need a custom destination.

## File manager integration

Open **Settings → File manager integration** and choose **Register**. x writes a
desktop entry and icon under `$XDG_DATA_HOME` (usually `~/.local/share`), then
registers itself as the default handler for common archive formats. After that,
double-clicking an archive in the file manager opens it in x, and **Open with**
lists x for archives. **Remove** deletes the desktop entry and icon.

The desktop entry points at the running executable, so register again after
moving x to a different path.

## Command line

`x ARCHIVE` extracts. With no `-o` or `--here`, it uses smart extraction in the
current folder. Giving a destination extracts directly into it; add `--smart`
to keep smart layout there.

```bash
x archive.zip                         # smart extraction in the current folder
x archive.zip -o out                  # extract directly into out
x archive.zip -o out --smart          # smart extraction under out
x archive.zip --here                  # extract into the archive's folder
x archive.zip --overwrite replace     # choose replace (default: rename)
x archive.zip -p secret               # password for an encrypted archive
```

`pack` creates an archive. The output extension selects the format, or
`--format` overrides it.

```bash
x pack Documents -o backup.zip        # ZIP by extension
x pack Documents photos -o backup.7z  # 7Z by extension
x pack Documents --format 7z          # backup 7z next to Documents
x pack private -o private.zip -p secret --encrypt-headers
x pack Documents -o backup.zip -l 9 --test
```

Other commands:

```bash
x list archive.zip
x test archive.zip
x detect renamed.bin
x formats
x --mode gui archive.zip              # open in the desktop interface
x --mode cli                          # print command help
```

When an encrypted archive needs a password and `-p` is omitted, x prompts on an
interactive terminal. `--overwrite` accepts `error`, `replace`, `skip`, or
`rename`; terminal extraction defaults to `rename` so existing files are kept.
The engine detects archive content first, with the filename extension as a
fallback, so renamed archives still open.

## Diagnostics

x writes a diagnostic log next to its settings, at
`$XDG_CONFIG_HOME/x/x.log` (usually `~/.config/x/x.log`). The log is capped at
2 MiB; when the next record would exceed that limit, old contents are cleared
and a truncation marker is written.

```bash
x log             # print the log path
x log --open      # open the log folder
```

The same path is shown under **Settings → General → Log file**, with an
**Open log folder** button. Set `X_LOG_LEVEL=debug` for detailed records.
