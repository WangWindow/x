# Third-party notices

x includes and links to third-party components. They are not covered by the root [MIT License](LICENSE) and retain their upstream licenses and notices.

## 7-Zip SDK

x builds the `Format7zF` bundle from the [7-Zip SDK](https://github.com/ip7z/7zip), which is checked out as a Git submodule at `crates/format7z/native/sdk`.

The SDK contains components covered by the GNU LGPL 2.1 or later, BSD 2-Clause, BSD 3-Clause, and public-domain notices. Its RAR decompression code also carries the unRAR license restriction: it must not be used to recreate the proprietary RAR compression algorithm or to develop a RAR-compatible archiver.

The complete upstream notices are kept in the SDK submodule:

- [`License.txt`](crates/format7z/native/sdk/DOC/License.txt)
- [`copying.txt`](crates/format7z/native/sdk/DOC/copying.txt)
- [`unRarLicense.txt`](crates/format7z/native/sdk/DOC/unRarLicense.txt)

Release archives include these files under `licenses/7zip/`.

## Rust dependencies and UI libraries

x also uses third-party Rust crates, including the [CPUI](https://github.com/DEEIX-AI/cpui) toolkit and its rendering layer (Apache-2.0), [winit](https://github.com/rust-windowing/winit), [softbuffer](https://github.com/rust-windowing/softbuffer), [AccessKit](https://accesskit.dev/), [HarfRust](https://github.com/harfbuzz/harfrust) and [Skrifa](https://github.com/googlefonts/fontations). These dependencies retain their own licenses; x's MIT License does not relicense them. The resolved versions are recorded in [`Cargo.lock`](Cargo.lock), and each dependency's upstream package metadata and source notice are authoritative.
