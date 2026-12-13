# Relay · Codex evidence pack

Relay is a new native Windows terminal project built with Rust, GPUI, and ConPTY. It supports local shells, saved SSH connections, and a native SFTP browser.

- [Public source](https://github.com/yagnasivasai/relay)
- [Commit history](https://github.com/yagnasivasai/relay/commits/main/)
- [Published Windows release](https://github.com/yagnasivasai/relay/releases/tag/v0.1.0)
- [Build and run instructions](README.md#build-and-run-on-windows)
- [Agent instructions](AGENTS.md)

## Lifecycle

| Stage | Codex-assisted work | Evidence |
| --- | --- | --- |
| Discovery | Compared the cost of carrying raw terminal bytes through Electron with a Rust PTY, VT grid, and viewport renderer. Identified burst throughput and input latency as separate measurements. | [Native architecture and measurement notes](TERMINAL.md#concurrency-and-measurement) |
| Design | Chose a native GPUI workspace with tabbed terminal panes, in-process SSH, and a file drawer. Retained Windows Credential Manager and host-key verification for saved connections. | [Workspace and connection guide](TERMINAL.md) |
| Implementation | Built and refined ConPTY rendering, SSH and SFTP interactions, tab overflow, recent profiles, and startup selection. Fixed saved-address persistence and packaged a Windows icon. | [Application](terminal/app/src/main.rs), [terminal canvas](terminal/app/src/terminal_element.rs), [SSH core](terminal/terminal-core/src/ssh.rs), [icon resource](terminal/app/relay.rc) |
| Verification | Ran the Windows ConPTY and workspace smoke checks, loopback SSH/SFTP fixtures, and the scrollback benchmark. The benchmark measures terminal/search behavior independently of networking. | [Smoke entry points](terminal/app/src/main.rs), [SFTP fixture](terminal/app/src/sftp_gui_test.rs), [SSH tests](terminal/terminal-core/src/ssh/tests.rs), [burst harness](terminal/terminal-core/examples/burst.rs) |
| Delivery | Split the CI checks and configured version-tag publishing. Verified the public source and published release links anonymously. | [GitHub Actions workflow](.github/workflows/build.yml), [release page](https://github.com/yagnasivasai/relay/releases/tag/v0.1.0) |

## Codex capabilities and models

- **Codex agent, GPT-6-based** — identified in the submission-preparation session. Exact model identifiers for earlier sessions are unavailable.
- **Workspace editing and terminal tools** — inspected Rust and Cargo code, implemented fixes, ran benchmarks, and exercised the Windows builds.
- **Documentation research** — checked GPUI layout/focus examples and GitHub Actions behavior against upstream documentation.
- **Review and iteration** — diagnosed screenshot-reported UI problems, retested fixes, and documented remaining live integration checks. GitHub Actions was used for CI. This pack does not claim a formal `@codex` PR review or a scheduled automation.

## Observed checks and limits

- Windows smoke checks exercised the ConPTY-to-GPUI paint path, pane closure, keyboard focus, tab overflow, and layouts at 620 and 1190 logical pixels at 125% scaling.
- The local submission workspace passed 26 Cargo tests, with 7 environment-dependent tests excluded from the default run. All three interactive Windows SFTP fixtures passed when run separately.
- The Windows loopback fixtures verified embedded SFTP rendering and checked a file and a nested folder file byte for byte.
- An optimized scrollback run on a 25,000-line ASCII history measured a median search time of 127.28 ms before and 115.21 ms after the change, over nine scans per build. This was a local comparison and does not establish a PTY throughput or FPS improvement.
- The public repository and the `v0.1.0` release were verified by unauthenticated GitHub API requests on December 13, 2026. The published tag predates the newest local workspace changes.
- A filename and recognizable-token scan of tracked files and local commit history found no matching private key files or common credential markers. This scan cannot establish that the project contains no confidential material. The evidence pack uses fixtures and omits live host details, private keys, and screenshots containing connection data.
- A live SFTP drop to File Explorer and additional display scaling levels still need manual verification.
