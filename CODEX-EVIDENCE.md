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
| Implementation | Built and refined ConPTY rendering, SSH and SFTP interactions, tab overflow, recent profiles, and startup selection. Fixed saved-address persistence and split targeting when toolbar controls take focus. Added multi-context Kubernetes checks, command suggestions, and direct access to a run’s transcript. | [Application](terminal/src/main.rs), [terminal canvas](terminal/src/terminal/grid.rs), [SSH core](terminal/src/terminal_core/ssh.rs), [Kubernetes command handling](terminal/src/kubernetes/plan.rs), [session logs](terminal/src/terminal/session_log.rs) |
| Verification | Consolidated Relay into a single Cargo crate under `terminal/` and moved tests under the root `tests/` directory. Added smoke coverage for split focus, tab overflow, and narrow and wide layouts. CI compiles test binaries before running the timed SFTP panel fixture. | [Windows smoke runner](tests/windows-smoke.ps1), [workspace smoke scenario](tests/smoke/workspace.rs), [SFTP fixture](tests/integration/sftp_gui.rs), [SSH tests](tests/unit/ssh.rs), [Kubernetes tests](tests/unit/kubernetes.rs) |
| Delivery | GitHub Actions runs formatting, strict Clippy, workspace tests, and the loopback SFTP test in CI. The tagged release workflow reuses those checks, builds x64 and ARM64 binaries, and runs both smoke checks on native Windows runners for each architecture before publishing versioned executables, SHA-256 checksums, licenses, and GitHub-generated notes. | [CI](.github/workflows/ci.yml), [Release](.github/workflows/release.yml) |

## Codex capabilities and models

Local rollout logs and the Codex desktop saved-chat index cover **2026-12-12 through 2026-12-22 UTC**. The private export contains **28 Relay records**, including automated approval review, with **277 user messages** and **860 assistant messages**. Cross-checking the desktop index recovered **54 additional messages** after deduplication. Assistant messages include commentary where recorded. All 705 text messages in the accessible saved-chat index were accounted for after the cross-check. Seven automated approval records had no user or assistant transcript. Per-chat coverage and missing metadata are listed in the private audit.

The work used Rust and workflow editing, Cargo and Git verification, documentation research, Windows desktop and accessibility inspection, and local performance measurement. The private archive includes a single chronological Markdown transcript, per-turn metadata, and aggregate tool-call counts. It keeps user and assistant text out of this repository.

### Recorded token usage and time

| Activity | Model | Effort | Turns with tokens | Recorded tokens | Timed turns | Summed duration |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| Approval review | `codex-auto-review` | Low | 150 | 12,247,299 | 150 | 0:11:14.932 |
| Project chat | `Unknown` | Unknown | 0 | 0 | 42 | 0:04:39.351 |
| Project chat | `gpt-6.2-sol` | High | 21 | 88,989,115 | 21 | 2:38:11.691 |
| Project chat | `gpt-6.2-sol` | Low | 105 | 313,748,662 | 105 | 7:36:16.221 |
| Project chat | `gpt-6.2-sol` | Medium | 74 | 375,513,882 | 74 | 11:18:37.980 |
| Project chat | `gpt-6.3-astra` | Low | 9 | 13,788,624 | 9 | 1:48:54.209 |
| Project chat | `gpt-6.3-astra` | Medium | 6 | 17,860,980 | 6 | 0:55:25.502 |
| **Combined recorded totals** | | | **365** | **822,148,562** | **407** | **24:33:19.886** |

Token totals sum observed usage increments, deduplicated within each turn. They include cached input as recorded by Codex and do not represent billed tokens. Duration sums completed turns with recorded timing, so concurrent activity can overlap. Missing fields remain unavailable in the archive. These counts describe the accessible local records and can omit deleted sessions, unsynced devices, attachments, and activity absent from the logs. The earlier archive is preserved separately.

## Feature evidence

| Area | Work evidenced | Where to look |
| --- | --- | --- |
| Terminal and workspace | Split-pane targeting, text selection, searchable scrollback, fonts, themes, compact spacing, and an animated active-tab border | [Feature guide](RELAY-FEATURES.md), [workspace smoke scenario](tests/smoke/workspace.rs) |
| Remote sessions | Saved SSH and EC2 connections, OpenSSH import, host-key verification, and SFTP transfers | [Connection guide](RELAY-FEATURES.md#ssh-and-ec2-connections), [SFTP guide](RELAY-FEATURES.md#browse-and-transfer-files-with-sftp), [SSH loopback tests](tests/unit/ssh.rs) |
| Kubernetes | Kubeconfig and context selection, presets, local command validation, Tab-to-accept suggestions, and persistent run logs | [Kubernetes guide](RELAY-FEATURES.md#kubernetes), [command tests](tests/unit/kubernetes.rs), [transcript tests](tests/unit/session_log.rs) |
| Windows builds and delivery | Debug and release executables, formatting and Clippy gates, SFTP fixture and smoke jobs, versioned release assets, and checksums | [Build instructions](README.md#download-and-run-from-source-on-windows), [Windows CI](.github/workflows/ci.yml), [Release](.github/workflows/release.yml) |

## Observed checks and limits

- The December 17 Windows MSVC run passed 57 active Cargo tests. A later Kubernetes session-log change passed 56 active tests, strict Clippy, and both Windows release smoke checks. The counts describe different revisions.
- Earlier local Windows smoke runs exercised the ConPTY-to-GPUI paint path, pane closure, keyboard focus, tab overflow, and layouts around 620 and 1190 logical pixels at 125% scaling. The current smoke scenario adjusts its requested wide layout to the available display.
- The loopback SFTP fixtures cover the embedded panel and verify file contents, including files in nested folders. Both EC2 checks are opt-in. The Windows build workflow builds and smoke-tests x64 and ARM64 on their respective runners.
- An optimized scrollback run on a 25,000-line ASCII history measured a median search time of 127.28 ms before and 115.21 ms after the change, over nine scans per build. This was a local comparison and does not establish a PTY throughput or FPS improvement.
- Published versions, release notes, and Windows downloads are listed in [GitHub Releases](https://github.com/yagnasivasai/relay/releases).
- A filename and recognizable-token scan of tracked files and local commit history found no matching private key files or common credential markers. This scan cannot establish that the project contains no confidential material. The evidence pack uses fixtures and omits live host details, private keys, and screenshots containing connection data.
- The optimized `checking` build passed both Windows smoke checks on the first run at 125% scaling, including the 620 px workspace and confirmation that switching themes updates both chrome bars. Formatting and all 99 active workspace tests passed. The earlier keyboard and contrast revision also passed at 100% and 150% on its first runs. Native 200% remains unverified.
- The accessibility pass added F6 and Shift+F6 focus navigation, a read-only terminal snapshot, keyboard resizing, and clearer control names. Windows UI Automation exposed the focused terminal as a named document. Spoken Narrator output across every panel remains unverified.
- The heavy-output fixture emitted 200,000 colored lines in 15.37 seconds. Over 803 steady-state samples, median and P95 grid paint times were 1.94 ms and 3.96 ms. Median and P95 repaint intervals were 16.88 ms and 18.65 ms. Windows GPU tracing was unavailable, so this did not measure GPU presentation time.
- A live SFTP drop to File Explorer.
