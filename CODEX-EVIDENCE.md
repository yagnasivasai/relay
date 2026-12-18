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
| Implementation | Built and refined ConPTY rendering, SSH and SFTP interactions, tab overflow, recent profiles, and startup selection. Fixed saved-address persistence and split targeting when toolbar controls take focus. Added multi-context Kubernetes checks, command suggestions, and direct access to a run’s transcript. | [Application](terminal/app/src/main.rs), [terminal canvas](terminal/app/src/terminal_element.rs), [SSH core](terminal/terminal-core/src/ssh.rs), [Kubernetes command handling](terminal/app/src/kubernetes.rs), [session logs](terminal/app/src/session_log.rs) |
| Verification | Moved Rust tests into crate test folders. Added smoke coverage for split focus, tab overflow, and narrow and wide layouts. CI compiles test binaries before running the timed SFTP panel fixture. | [Windows smoke runner](tests/windows-smoke.ps1), [workspace smoke scenario](terminal/app/tests/smoke/workspace.rs), [SFTP fixture](terminal/app/tests/integration/sftp_gui.rs), [SSH tests](terminal/terminal-core/tests/unit/ssh.rs), [Kubernetes tests](terminal/app/tests/unit/kubernetes.rs) |
| Delivery | GitHub Actions runs formatting and strict Clippy in separate Windows jobs. It runs workspace and loopback SFTP tests, builds x64 and ARM64 binaries, and runs both smoke checks on x64. Version tags publish versioned executables, SHA-256 checksums, licenses, and GitHub-generated notes after the required jobs pass. | [GitHub Actions workflow](.github/workflows/build.yml) |

## Codex capabilities and models

- Local records for the Relay checkout from December 12–18, 2026 contained six user-facing chats, 125 user messages, and 319 assistant responses, including commentary. They also contained nine separate automatic approval-review records.
- Recorded work included Rust and workflow edits, shell commands for Cargo verification and Git inspection, upstream documentation research, and MCP tool use. Automated approval review was recorded separately from the project chats.
- The private evidence archive contains per-message timestamps, per-turn timing, token counters, and observed tool events.

### Recorded token usage and time

| Activity | Model | Effort | Turns with tokens | Total tokens | Timed turns | Recorded time (h:mm:ss.sss) |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| User chats | `gpt-6.2-sol` | Low | 82 | 178,269,994 | 82 | 5:18:35.186 |
| User chats | `gpt-6.2-sol` | Medium | 17 | 63,166,943 | 16 | 1:55:01.411 |
| User chats | `gpt-6.2-sol` | High | 21 | 88,989,115 | 21 | 2:38:11.691 |
| **User chat subtotal** | | | **120** | **330,426,052** | **119** | **9:51:48.288** |
| Automatic approval review | `codex-auto-review` | Low | 83 | 7,287,627 | 83 | 0:08:01.066 |
| **Combined recorded totals** | | | **203** | **337,713,679** | **202** | **9:59:49.354** |

Token totals use the last available cumulative usage record for each turn. Recorded time sums turn durations, so overlapping activity can count toward both rows. One user-chat turn had token data without a duration, and one automatic approval-review turn had neither. The table covers the local Relay records in the private archive.

## Feature evidence

| Area | Work evidenced | Where to look |
| --- | --- | --- |
| Terminal and workspace | Split-pane targeting, text selection, searchable scrollback, fonts, themes, compact spacing, and an animated active-tab border | [Feature guide](RELAY-FEATURES.md), [workspace smoke scenario](terminal/app/tests/smoke/workspace.rs) |
| Remote sessions | Saved SSH and EC2 connections, OpenSSH import, host-key verification, and SFTP transfers | [Connection guide](RELAY-FEATURES.md#ssh-and-ec2-connections), [SFTP guide](RELAY-FEATURES.md#browse-and-transfer-files-with-sftp), [SSH loopback tests](terminal/terminal-core/tests/unit/ssh.rs) |
| Kubernetes | Kubeconfig and context selection, presets, local command validation, Tab-to-accept suggestions, and persistent run logs | [Kubernetes guide](RELAY-FEATURES.md#kubernetes), [command tests](terminal/app/tests/unit/kubernetes.rs), [transcript tests](terminal/app/tests/unit/session_log.rs) |
| Windows builds and delivery | Debug and release executables, formatting and Clippy gates, SFTP fixture and smoke jobs, versioned release assets, and checksums | [Build instructions](README.md#download-and-run-from-source-on-windows), [Windows CI](.github/workflows/build.yml) |

## Observed checks and limits

- The December 17 Windows MSVC run passed 57 active Cargo tests. A later Kubernetes session-log change passed 56 active tests, strict Clippy, and both Windows release smoke checks. The counts describe different revisions.
- Earlier local Windows smoke runs exercised the ConPTY-to-GPUI paint path, pane closure, keyboard focus, tab overflow, and layouts around 620 and 1190 logical pixels at 125% scaling. The current smoke scenario adjusts its requested wide layout to the available display.
- The loopback SFTP fixtures cover the embedded panel and verify file contents, including files in nested folders. Both EC2 checks are opt-in. CI executes the x64 binary and compiles the ARM64 binary.
- An optimized scrollback run on a 25,000-line ASCII history measured a median search time of 127.28 ms before and 115.21 ms after the change, over nine scans per build. This was a local comparison and does not establish a PTY throughput or FPS improvement.
- Published versions, release notes, and Windows downloads are listed in [GitHub Releases](https://github.com/yagnasivasai/relay/releases).
- A filename and recognizable-token scan of tracked files and local commit history found no matching private key files or common credential markers. This scan cannot establish that the project contains no confidential material. The evidence pack uses fixtures and omits live host details, private keys, and screenshots containing connection data.
- A live SFTP drop to File Explorer and additional display scaling levels still need manual verification.
