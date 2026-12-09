# Development

x is a Rust workspace with three crates:

- `crates/format7z`: safe low-level wrapper around the embedded 7-Zip
  `Format7zF` SDK and its C ABI bridge.
- `crates/x-archive`: application archive layer with filesystem adapters,
  overwrite and extraction policies, smart extraction, selected extraction,
  atomic output, and the high-level operation API.
- `crates/x-app`: the single `x` executable containing the CLI and the CPUI
  desktop interface.

## Build

The 7-Zip SDK is a Git submodule. Initialize it before building:

```bash
git submodule update --init --recursive
cargo build --release -p x-app
```

The executable is `target/release/x`. For development:

```bash
cargo run -p x-app -- --help
cargo run -p x-app
```

The native build currently targets Linux. The released binary statically links
the 7-Zip `Format7zF` provider; it does not load a system `7z` or `7z.so` at
runtime.

## Packages

The release workflow builds Debian, pacman, and portable packages for x64 and
arm64, then verifies each by extracting it and running `x --version`. See
[Install](../README.md#install) for package names and requirements.

To build packages locally from an existing release binary:

```bash
packaging/linux/build-deb.sh target/release/x 0.1.0 amd64 dist
packaging/linux/build-pacman.sh target/release/x 0.1.0 x86_64 dist
```

Debian packages are built on Ubuntu 24.04 and require glibc 2.39 or newer.

## Archive engine

x embeds the official [7-Zip SDK](https://github.com/ip7z/7zip), specifically
its [`Format7zF` bundle](https://github.com/ip7z/7zip/tree/main/CPP/7zip/Bundles/Format7zF).
`Format7zF` provides the archive handlers and codecs, including LZMA/LZMA2 where
applicable; x does not implement a separate compression algorithm.

The provider handles detection, listing, testing, extraction, and creation,
including split-volume and password-protected archives. See
[`THIRD_PARTY_NOTICES.md`](../THIRD_PARTY_NOTICES.md) and the upstream notices
under `crates/format7z/native/sdk/DOC/` before redistributing binaries.
