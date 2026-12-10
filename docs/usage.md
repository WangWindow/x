# Using x

`x` opens the archive browser when run without arguments, or opens an archive
when given a path:

```bash
x                    # open the archive browser
x backup.7z          # open an archive directly
x -- -backup.7z      # open a path that starts with a dash
```

The desktop interface includes a folder tree, a sortable multi-select entry
table, extraction and compression dialogs, cancellable progress, password
prompts, recent archives, and English or Simplified Chinese text.

## Drag and drop

Drop an archive onto the window to open it. Drop files or folders to start a new
archive, or drop them into the compress dialog to add them to the source list.
Dropping several archives opens the first one; archives are opened one at a
time.

Double-click a file entry, or select it and press Enter, to extract that entry to
`$XDG_CACHE_HOME/x/preview` and open it with the default application. The table's
context menu can extract, copy full names, and open the archive location.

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

```bash
x list archive.zip
x test archive.zip
x extract archive.zip                 # extract into the current directory
x extract archive.zip --here          # extract into the archive's folder
x extract archive.zip --smart         # choose a safe subfolder
x extract archive.zip -o out --overwrite replace --password secret
x create backup.7z Documents --level 9 --test
x create private.7z Documents --password secret --encrypt-headers
x detect renamed.bin
x formats
```

The CLI defaults to the current directory when extracting, prompts for a
password with `--password-prompt`, and does not rely on the filename extension
to choose a handler: archive content wins, with the extension as a fallback.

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
