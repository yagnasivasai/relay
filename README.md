# Relay

**A native Windows terminal built with Rust and GPUI.**

Relay uses ConPTY on Windows x64 and supports local shells, SSH connections, and an integrated SFTP browser.

## Run the Windows release

Download [relay.exe from v0.1.0](https://github.com/yagnasivasai/relay/releases/download/v0.1.0/relay.exe) and open it on Windows x64. It opens a local terminal. Use **Settings > Connections** to add an SSH login.

## Build and run on Windows

Install the x64 MSVC Rust toolchain, Visual Studio C++ build tools, and a Windows SDK. From the repository root:

```powershell
cargo build --release --locked -p relay
& target/release/relay.exe
```

See the [terminal guide](TERMINAL.md) for profiles, configuration, keyboard shortcuts, and tests. See the [Codex evidence pack](CODEX-EVIDENCE.md) for project history, verification, and limits.

## Contributing

Run formatting and workspace checks from the repository root.

```powershell
cargo fmt --all --check
cargo test --locked --workspace
```

## Attribution

Relay is distributed under the [MIT License](LICENSE). Profile icons come from [Devicon](https://github.com/devicons/devicon/tree/v2.17.0) and Lucide. See the [Devicon license](LICENSE-DEVICON) and [Lucide notices](LICENSE-LUCIDE).
