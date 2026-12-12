# Relay

**A native Windows terminal built with Rust and GPUI.**

Relay uses ConPTY on Windows x64 and supports local shells, SSH connections, and an integrated SFTP browser.

## Build and run on Windows

Install the x64 MSVC Rust toolchain, Visual Studio C++ build tools, and a Windows SDK. From the repository root:

```powershell
cargo build --release --locked -p relay
& target/release/relay.exe
```

See the [terminal guide](TERMINAL.md) for profiles, configuration, keyboard shortcuts, and tests. The project is distributed under the [MIT license](LICENSE).

## Contributing

Run formatting and workspace checks from the repository root.

```powershell
cargo fmt --all --check
cargo test --locked --workspace
```
