# format7z

Rust bindings to the 7-Zip Format7zF engine for detecting, listing, testing,
extracting and creating archives. The crate includes the native sources and
links the engine statically. You do not need a system installation of 7-Zip.

Build on Linux x86-64 or AArch64 with Rust 1.100 or newer, a C compiler,
a C++17 compiler, GNU Make and `ar`.

```sh
cargo add format7z
```

To verify an archive, save this example in `src/main.rs` and run
`cargo run -- backup.zip`. It prints the number of verified entries.

```rust
use format7z::{ArchiveEngine, OperationContext, TestOptions};
use std::fs::File;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args_os().nth(1).ok_or("expected an archive path")?;
    let mut file = File::open(path)?;
    let engine = ArchiveEngine::load()?;
    let report = engine.test(&mut file, &OperationContext::new(), &TestOptions::default())?;
    println!("Verified {} entries", report.entries_completed);
    Ok(())
}
```

The original bindings use the [MIT license](LICENSE).
The bundled 7-Zip sources retain their [upstream licenses](https://github.com/WangWindow/7zip/blob/d3296e39e1f1f92c7b41c0c3848e65640428d42d/DOC/License.txt),
including the unRAR restriction for RAR code.
