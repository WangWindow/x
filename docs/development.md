# Development

The workspace separates the command-line interface from the archive engine.

- [x-app](../crates/x-app/src/cli.rs) parses arguments and runs the `x`
  executable. [Packing](../crates/x-app/src/cli/pack.rs),
  [unpacking](../crates/x-app/src/cli/unpack.rs), [list views](../crates/x-app/src/cli/list.rs),
  [progress](../crates/x-app/src/cli/progress.rs) and
  [password handling](../crates/x-app/src/cli/password.rs) are separate modules.
- [x-archive](../crates/x-archive/src/lib.rs) provides path-based operations,
  extraction policies, numbered volumes and atomic output.
- [format7z](../crates/format7z/src/lib.rs) wraps the embedded 7-Zip SDK
  behind a C ABI bridge.

## Build

On Linux, install Rust (see the minimum version in [Cargo.toml](../Cargo.toml)),
a C/C++ compiler and Make. Initialize the SDK submodule and build the binary.

```bash
git submodule update --init --recursive
cargo build --release -p x-app
target/release/x --help
```

The executable statically links `format7z` from the local `crates/format7z`
directory. It runs without a system installation of 7-Zip.

## Developing format7z

The library has its own [manifest](../crates/format7z/Cargo.toml) and
[license](../crates/format7z/LICENSE). The root workspace uses a path
dependency, so local library changes are available to `x` immediately.
Building `x` uses the root profiles. Building the library separately uses
its own profiles.

Run the library tests separately from the workspace tests. To verify the
package with the full SDK, run these commands from the repository root.

```bash
cargo test --manifest-path crates/format7z/Cargo.toml
cargo package --manifest-path crates/format7z/Cargo.toml
```

## Rust API

Use [`x-archive`](../crates/x-archive/src/lib.rs) for local files. The
[path helpers](../crates/x-archive/src/convenience.rs) infer the output format,
verify a new archive before publishing it and plan smart extraction.

```rust
fn main() -> x_archive::ArchiveResult<()> {
    x_archive::pack(["notes", "photos"], "backup.zip")?;
    let folder = x_archive::extract("backup.zip", "restored")?;
    println!("{}", folder.display());
    Ok(())
}
```

`pack` rejects an existing output and directly selected symbolic links.
The [filesystem source](../crates/x-archive/src/filesystem.rs) skips symbolic
links during recursion. Check `report.symlinks_skipped` for the count and
`report.warnings` for the summary. `extract` renames conflicts and returns the
resolved folder. Use `ArchiveOptions::with_password` with `extract_with_options`
or `test_archive_path` for a known password. Use `create_new_archive` for custom
compression settings with atomic protection against an existing output,
or `create_archive` for deliberate replacement. Build the API reference with
`cargo doc -p x-archive --no-deps`.

To show extraction progress, call `load_archive` once and use
`LoadedArchive::unpacked_size` as the total for `LoadedArchive::extract_to`.
With `ArchiveOptions::with_progress`, creation reports the source size in
`ProgressEvent::Started`. Treat `Finished` as the end of the engine operation.
The path operation can still fail during verification or final output.

Set `CreateOptions::volume_size` in bytes and pass a base name ending in
`.zip` or `.7z` to either path-based creation function. The [writer](../crates/x-archive/src/volumes/writer.rs)
splits the completed stream, publishing `.001` last. Allow space on the output
filesystem for the full temporary archive plus one part. The [reader](../crates/x-archive/src/volumes/reader.rs)
seeks across sibling files without creating a joined copy.

## Parallelism

[`ThreadBudget`](../crates/format7z/src/parallelism.rs) uses the process CPU
allowance and half of available memory, including cgroup v2 limits. It
estimates 64 MiB per codec thread and 256 MiB per concurrent archive, with
at least one worker. These estimates guide scheduling. Actual memory use
depends on the codec and dictionary.

Use `ArchiveOptions::for_budget(ThreadBudget::detect(NonZeroU32::new(4)))`
to request up to four codec threads. The [batch runner](../crates/x-app/src/cli/batch.rs)
splits one budget among workers. The [native bridge](../crates/format7z/native/bridge.cpp)
passes `mt` and `memuse` to the 7z, ZIP, XZ and bzip2 handlers alongside
compression options. Other handlers keep their defaults.

## Local verification

```bash
cargo fmt --all --check
cargo test --workspace
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo doc --workspace --no-deps
```

For interoperability checks, create a numbered ZIP and a numbered 7z with
`x pack sample.bin -o sample.7z -s 64K --test`. Use a file larger than one part after
compression. Extract each set with 7-Zip, then reverse the tools and compare
the extracted bytes with the originals. Test a missing part separately.

## CI and releases

[CI](../.github/workflows/ci.yml) runs `cargo build --bin x` on pull requests
and pushes to `main`. Version tags and manual dispatch trigger the
[release workflow](../.github/workflows/release.yml), which builds Linux x64
and arm64 binaries and publishes them with checksums and licenses.

## Archive engine

x embeds the official [7-Zip SDK](https://github.com/ip7z/7zip), specifically
its [`Format7zF` bundle](https://github.com/ip7z/7zip/tree/main/CPP/7zip/Bundles/Format7zF).
`Format7zF` provides the archive handlers and codecs, including LZMA/LZMA2 where
applicable. x does not implement a separate compression algorithm.

The provider handles detection, listing, testing, extraction, and creation,
including split-volume and password-protected archives. See the upstream notices
under `crates/format7z/native/sdk/DOC/` before redistributing binaries.
