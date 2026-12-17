# Relay · Codex evidence pack

Relay is a native Windows terminal built with Rust, GPUI, and ConPTY. It supports local shells, split panes, saved SSH and EC2 connections, an integrated SFTP browser, and a Kubernetes tab for running read-only `kubectl` commands across selected contexts.

- [Public source](https://github.com/yagnasivasai/relay)
- [Commit history](https://github.com/yagnasivasai/relay/commits/main/)
- [Windows releases](https://github.com/yagnasivasai/relay/releases)
- [Build and run from source](README.md#download-and-run-from-source-on-windows)
- [Find debug and release executables](README.md#find-and-open-the-built-executable)
- [Relay features and usage](RELAY-FEATURES.md)
- [Agent instructions](AGENTS.md)

## Lifecycle

| Stage | Codex-assisted work | Evidence |
| --- | --- | --- |
| Discovery | Compared the cost of carrying raw terminal bytes through Electron with a Rust PTY, VT grid, and viewport renderer. Identified burst throughput and input latency as separate measurements. | [Native architecture and measurement notes](RELAY-FEATURES.md#concurrency-and-measurement) |
| Design | Chose a native GPUI workspace with tabbed terminal panes, in-process SSH, and a file drawer. Retained Windows Credential Manager and host-key verification for saved connections. | [Workspace and connection guide](RELAY-FEATURES.md) |
| Implementation | Built and refined ConPTY rendering, SSH and SFTP interactions, tab overflow, recent profiles, and startup selection. Fixed saved-address persistence and split targeting when toolbar controls take focus. The Kubernetes tab supports selecting contexts from multiple kubeconfig files, presets, and result export. | [Application](terminal/app/src/main.rs), [terminal canvas](terminal/app/src/terminal_element.rs), [SSH core](terminal/terminal-core/src/ssh.rs), [Kubernetes command handling](terminal/app/src/kubernetes.rs) |
| Verification | Moved Rust tests into crate test folders. Added smoke coverage for split focus, tab overflow, and narrow and wide layouts. CI compiles test binaries before running the timed SFTP panel fixture. | [Windows smoke runner](tests/windows-smoke.ps1), [workspace smoke scenario](terminal/app/tests/smoke/workspace.rs), [SFTP fixture](terminal/app/tests/integration/sftp_gui.rs), [SSH tests](terminal/terminal-core/tests/unit/ssh.rs), [Kubernetes tests](terminal/app/tests/unit/kubernetes.rs) |
| Delivery | GitHub Actions runs formatting and strict Clippy in separate Windows jobs. It runs workspace and loopback SFTP tests, builds x64 and ARM64 binaries, and runs both smoke checks on x64. Version tags publish versioned executables, SHA-256 checksums, licenses, and GitHub-generated notes after the required jobs pass. | [GitHub Actions workflow](.github/workflows/build.yml) |

## Codex capabilities and models

- **Codex agent, GPT-6-based** — identified in the submission-preparation session. Exact model identifiers for earlier sessions are unavailable.
- **Workspace editing and terminal tools** — inspected Rust and Cargo code, implemented fixes, ran benchmarks, and exercised the Windows builds.
- **Documentation research** — checked GPUI layout/focus examples and GitHub Actions behavior against upstream documentation.
- **Review and iteration** — diagnosed screenshot-reported UI problems, retested fixes, and documented remaining live integration checks. GitHub Actions was used for CI. This pack does not claim a formal `@codex` PR review or a scheduled automation.

## Observed checks and limits

- The Windows MSVC workspace passed formatting, strict Clippy, and all 57 active Cargo tests on December 17, 2026. Eight opt-in tests were skipped by the default run.
- Earlier local Windows smoke runs exercised the ConPTY-to-GPUI paint path, pane closure, keyboard focus, tab overflow, and layouts around 620 and 1190 logical pixels at 125% scaling. The current smoke scenario adjusts its requested wide layout to the available display.
- The loopback SFTP fixtures cover the embedded panel and verify file contents, including files in nested folders. Both EC2 checks are opt-in. CI executes the x64 binary and compiles the ARM64 binary.
- An optimized scrollback run on a 25,000-line ASCII history measured a median search time of 127.28 ms before and 115.21 ms after the change, over nine scans per build. This was a local comparison and does not establish a PTY throughput or FPS improvement.
- Published versions, release notes, and Windows downloads are listed in [GitHub Releases](https://github.com/yagnasivasai/relay/releases).
- A filename and recognizable-token scan of tracked files and local commit history found no matching private key files or common credential markers. This scan cannot establish that the project contains no confidential material. The evidence pack uses fixtures and omits live host details, private keys, and screenshots containing connection data.
- A live SFTP drop to File Explorer and additional display scaling levels still need manual verification.
