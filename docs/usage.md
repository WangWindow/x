# Using x

Run `x` for a command overview or `x <command> -h` for options.

## Pack

```bash
x pack Documents                       # create Documents.zip beside the folder
x pack .                               # archive this folder in its parent
x pack notes photos -o backup.7z -t    # verify before saving
x pack Documents -o backup.zip -l 9    # maximum compression
```

Choose an output outside the source folder. The output extension selects
the format. Use `-f` or `--format` to override it. Automatic names avoid
collisions. An explicit single-file output can replace an existing archive.

x skips symbolic links inside folders and reports their count. Selecting
a symbolic link directly as a source is an error.

## Unpack

```bash
x unpack backup.zip                   # smart layout in the current folder
x backup.zip                          # same command, shorter
x unpack backup.zip -o out            # extract directly into out
x unpack backup.zip -o out --smart    # group loose top-level entries
x unpack backup.zip --here            # beside the archive
x unpack backup.zip --overwrite skip  # keep conflicting files
```

Smart layout keeps a single top-level item and groups multiple items under
the archive name. An explicit destination uses direct extraction unless
you add `--smart`. Use `x unpack -- -backup.zip` for a name starting with
a dash. Use `x unpack list` or `x -- list` for an archive named `list`.

| Overwrite mode | Behavior |
| --- | --- |
| `rename` (default) | Give the incoming file or folder a free name |
| `skip` | Keep existing paths and skip conflicting entries |
| `error` | Stop on a conflict |
| `replace` | Replace existing files |

## Inspect and verify

```bash
x list backup.zip          # names and metadata
x ls -1 backup.zip         # names only, one per line
x test backup.zip          # verify file data
x detect renamed.bin       # identify an archive
x formats                  # supported formats and methods
```

Use `-f FORMAT` with `unpack`, `list` or `test` to override detection.

## Passwords

```bash
x pack notes -o private.zip -e
x pack notes -o private.7z --encrypt-headers -t
x unpack private.7z -o restored
```

`-e` (`--encrypt`) prompts twice with input hidden. The 7z header option
also hides file names. Listing, testing and unpacking prompt only when
needed in an interactive terminal.

For scripts, `--password-stdin` reads one line from standard input. Use it
with `pack`, `unpack`, `list` or `test`. A password supplied with
`-p PASSWORD` can appear in shell history and process listings.

## Split volumes

```bash
x pack Documents -o backup.7z -s 100M -t
x list backup.7z.001
x test backup.7z.001
x unpack backup.7z.001 -o restored
```

Use `-s` (`--split`) with ZIP or 7z and a positive byte count or a binary
size such as `64K`, `100M` or `2G`. x writes numbered files starting at
`.001`. Existing parts are never replaced. Keep all parts together under
their original names. You can open any part of the set.

## Scripts

x writes results to standard output and diagnostics to standard error.
`x list -1` omits the header and count. Exit codes are 0 for success,
1 for operation failures and 2 for invalid arguments.

Existing scripts can still use `create` and `c` for `pack`, `extract` for
`unpack`, `ls` for `list` and `--volume-size` for `--split`.
x creates no configuration directory, history or log files.
