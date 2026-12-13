# Working on Relay

Relay is a native Windows terminal. The Cargo workspace is at the repository root. The GPUI application is in `terminal/app`; ConPTY, the VT grid, SSH, and SFTP transport are in `terminal/terminal-core`.

## Verify changes

Run these commands from the repository root with the Windows MSVC toolchain:

```powershell
cargo fmt --all -- --check
cargo test --locked --workspace
cargo build --locked --release -p relay
& .\target\release\relay.exe --smoke
& .\target\release\relay.exe --workspace-smoke
```

Changes that affect the native SFTP panel can be checked on an interactive Windows desktop with the loopback fixtures:

```powershell
cargo test --locked -p relay windows_sftp_ -- --ignored --test-threads=1
```

Use loopback fixtures and disposable profiles for tests. Keep host-key verification and the Windows Credential Manager integration intact. Leave private keys, real connection details, customer data, registry exports, and local logs out of commits and public evidence.

GitHub Actions checks formatting, tests, and Windows builds. Publishing a release is a separate step triggered by a pushed `v*` tag after all checks pass.
