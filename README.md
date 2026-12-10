# x

x is a Bandizip-style archive manager for Linux. It ships as one executable:
run `x` for the CPUI desktop interface, or use the same binary for terminal
commands.

![x archive manager](assets/screenshot_1.png)

## Install

Release packages are available for x64 and arm64:

- Debian/Ubuntu: `x_<version>_amd64.deb`, `x_<version>_arm64.deb`
- Arch Linux: `x-<version>-1-x86_64.pkg.tar.zst`,
  `x-<version>-1-aarch64.pkg.tar.zst`
- Portable: `x-<target>.zip`

Download them from [Releases](https://github.com/WangWindow/x/releases):

```bash
sudo dpkg -i x_0.1.0_amd64.deb
sudo pacman -U x-0.1.0-1-x86_64.pkg.tar.zst
```

Replace the version and architecture as needed. Debian packages require glibc
2.39 or newer.

To build from source, see [Development](docs/development.md).

## Use

```bash
x                         # print command help
x --gui                   # open the archive browser
x backup.7z               # extract with smart layout
x backup.7z -o out        # extract into out
x pack notes photos -o backup.zip
x --gui backup.7z         # open an archive in the browser
x list archive.zip        # list from the terminal
```

The interface follows Bandizip: `Ctrl+E` extracts, `Ctrl+Shift+C` extracts to the
current folder, `Ctrl+Shift+S` uses smart extraction, and `F4` closes the
archive. Drag archives or files onto the window to open or create archives.

## Documentation

- [Using x](docs/usage.md): desktop interface, drag and drop, shortcuts, file
  manager integration, command-line examples, and diagnostics.
- [Development](docs/development.md): building, packaging, workspace layout,
  and the archive engine.
- [Third-party notices](THIRD_PARTY_NOTICES.md)

## License

x's original source code is released under the MIT License; see [LICENSE](LICENSE).
The embedded 7-Zip `Format7zF` SDK and other dependencies retain their upstream
licenses and notices.
