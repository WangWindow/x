# x

x is a command-line archive utility for Linux. Create, inspect, verify and
extract archives with the embedded 7-Zip engine.

```bash
x pack A B -o C.zip --test
x list C.zip
x unpack C.zip -o D
```

`x archive.zip` is shorthand for `x unpack archive.zip`. Incoming files get a
new name on conflict. Packing and unpacking show progress in the terminal.
Use `x list` for a tree, `x ls -l` for details or `x ls -1` for paths only.
Thread selection is automatic. Use `x unpack a.zip b.7z -j 4` to share four
codec threads across two archives, each in its own folder.

## Install

Download `x-linux-x86_64` or `x-linux-aarch64` from
[Releases](https://github.com/WangWindow/x/releases). Put it on your PATH
as `x` with executable permissions. For example, on Linux x64 run

```bash
install -Dm755 x-linux-x86_64 "$HOME/.local/bin/x"
```

x needs no configuration directory and keeps no history or log files.

## Documentation

- [Using x](docs/usage.md) covers passwords, split volumes and extraction options.
- [Development](docs/development.md) covers building, testing and the Rust API.
- [Development plan](docs/roadmap.md) lists upcoming checks.

## License

x's original source code uses the [MIT License](LICENSE).
The embedded 7-Zip SDK and other dependencies retain their own licenses.
