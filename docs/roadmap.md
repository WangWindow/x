# Development plan

Focus on the command-line tool and the [Rust archive API](development.md#rust-api).

1. Extend [volume tests](../crates/x-archive/src/volumes/tests.rs) with
   fixtures from independent ZIP and 7z writers.
2. Measure memory and time for large archive listings. Compare the current
   path-based implementation with the engine's streaming entry visitor.
3. Verify the [release binaries](../.github/workflows/release.yml) on
   Linux x64 and arm64 before publishing a new version.
