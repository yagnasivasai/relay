# Working on Relay

Relay is a native Windows terminal. The Cargo workspace is at the repository root. The GPUI application is in `terminal`; ConPTY, the VT grid, SSH, and SFTP transport are in the `terminal/src/terminal_core` module.

`main.rs` declares modules and delegates startup to `app.rs`. App code under `terminal/src` is grouped into `workspace/`, `connections/`, `ssh/`, `kubernetes/`, `sftp/`, `forwarding/`, `terminal/`, `themes/`, and `settings/`. The GPUI-free terminal and transport implementation remains under `terminal_core/`.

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

All tests live under the root `tests/` directory. App and terminal-core unit tests are in `tests/unit/app` and `tests/unit/terminal_core`. Desktop fixtures are in `tests/integration` and `tests/smoke`. The EC2 signing fixture and live login test are opt-in and skipped by the default workspace and CI runs.

[`ci.yml`](.github/workflows/ci.yml) runs formatting, Clippy, workspace tests, and the Windows SFTP panel loopback test for pushes to `main`, pull requests targeting `main`, and merge-queue checks for `main`. Pull requests and merge-queue checks also use [`windows-build.yml`](.github/workflows/windows-build.yml) to build Windows x64 and ARM64 and run both desktop smoke checks on each architecture's Windows runner. [`release.yml`](.github/workflows/release.yml) runs both sets of checks for pushed `v*` tags. Publishing requires all checks to pass and the tagged commit to be reachable from `main`. Run `powershell -File .\tests\windows-smoke.ps1` after a local release build to use the same smoke runner.
