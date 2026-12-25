# Relay

**A native Windows terminal built with Rust and GPUI.**

Relay uses ConPTY on Windows x64 and supports local shells, SSH connections, and an integrated SFTP browser.

## Run the Windows release

Download the Windows executable for your processor (x64 or ARM64) from the [Relay releases page](https://github.com/yagnasivasai/relay/releases) and open it. Use **Settings > Connections** to add an SSH login.

### Open a folder from File Explorer

In Relay, select **Settings > Windows integration > Open with Relay in File Explorer** to enable the context menu for your Windows account. You can do this from the downloaded executable without administrator privileges.

Right-click a folder or an empty area inside it to open a local shell there. In Windows 11, the entry is under **Show more options**. Select the setting again to remove the entry. If you move the executable, open it from its new location and enable the setting again.

## Download and run from source on Windows

Install Git for Windows, the Rust MSVC toolchain, Visual Studio C++ Build Tools, and a Windows SDK. Run these commands in Git Bash.

### 1. Clone the repository and fetch dependencies

```bash
git clone https://github.com/yagnasivasai/relay.git
cd relay
cargo fetch --locked
```

If you already cloned Relay, run `cargo fetch --locked` from the repository root.

### 2. Build and run Relay

```bash
cargo run --locked -p relay
```

The first build can take several minutes while Cargo compiles GPUI and the other dependencies.

### Find and open the built executable

Cargo creates each output folder when you build that profile. If you only ran the debug command, expect `target/debug/relay.exe`. A release build creates `target/release/relay.exe`. Each file reflects the last successful build of its own profile.

| Profile | Build or rebuild from the repository root | Open the existing executable from Git Bash |
| --- | --- | --- |
| Debug | `cargo build --locked -p relay` | `./target/debug/relay.exe` |
| Release | `cargo build --locked --release -p relay` | `./target/release/relay.exe` |

If you are already inside `target/debug` or `target/release`, run `./relay.exe` to open the executable in that folder. To run Cargo from the repository root again, use `cd ../..`. To build and launch the release profile in one command, run `cargo run --locked --release -p relay`.

### 3. Run offline after a successful build

```bash
cargo run --locked --offline -p relay
```

### Cargo flags

| Flag | Purpose |
| --- | --- |
| `--locked` | Uses the versions in `Cargo.lock` and fails if the lockfile needs to change. |
| `--offline` | Prevents Cargo from accessing the network. |
| `-p relay` | Selects the `relay` package from the workspace. |
| `--release` | Builds with release-mode optimizations. |

### Development commands

```bash
# Download dependencies
cargo fetch --locked

# Check compilation without producing an executable
cargo check --locked -p relay

# Build and run in debug mode
cargo run --locked -p relay

# Build and run with release optimizations
cargo run --locked --release -p relay
```

See the [Relay feature guide](RELAY-FEATURES.md) for instructions on using panes, profiles, SSH, SFTP, Kubernetes, and terminal settings. See the [Codex evidence pack](CODEX-EVIDENCE.md) for project history, verification, and limits.

## Contributing

Run formatting and workspace checks from the repository root.

```powershell
cargo fmt --all --check
cargo test --locked --workspace
```

## Attribution

Relay is distributed under the [MIT License](LICENSE). Profile icons come from [Devicon](https://github.com/devicons/devicon/tree/v2.17.0) and Lucide. See the [Devicon license](LICENSE-DEVICON) and [Lucide notices](LICENSE-LUCIDE).
## CI and releases

```mermaid
flowchart LR
    PR["Pull request to main or merge queue"] --> CI["CI checks"]
    PR --> Builds["Windows build and smoke matrix"]
    Main["Push to main"] --> CI
    Tag["Push a v* tag"] --> CI
    Tag --> Builds
    Builds --> X64["x64 build and smoke · windows-latest"]
    Builds --> ARM["ARM64 build and smoke · windows-11-arm"]
    CI --> Gate["Release checks passed"]
    X64 --> Gate
    ARM --> Gate
    Gate --> Publish["For tags reachable from main · publish binaries and checksums"]
```

CI checks include formatting, Clippy, workspace tests, and the SFTP panel fixture. Each architecture runs the ConPTY and workspace smoke tests on its own Windows runner. [CI](.github/workflows/ci.yml) · [Windows matrix](.github/workflows/windows-build.yml) · [Release](.github/workflows/release.yml)
