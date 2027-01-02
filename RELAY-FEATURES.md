# Relay features and how to use them

Relay is a native Windows terminal for local shells, remote connections, and Kubernetes checks. See the [README](README.md#download-and-run-from-source-on-windows) for installation, source builds, and executable paths.

## Tabs and panes

Use **Search settings** in the Settings tab to find an option by name or keyword. Click a result or press **Enter** to jump to the first match. **Connections** shows saved logins and their editor in the workspace. Drag the divider to resize the saved list or the Connections panel opened beside the terminal. On a narrow panel, the editor takes the place of the list until you save or cancel.

- Click **+** to open the default profile. Use **▼** to browse **Local shells**, your **Default** and custom connection folders, and **Kubernetes**. **Open tabs** lets you switch between tabs, and you can drag tabs to reorder them.
- Press **Ctrl+Shift+K** or click the title-bar search icon to open the **Quick switcher**. Search open tabs, saved connections by name, host, or folder, and actions such as **New tab**, **Split right**, and **Settings**. Use **↑** and **↓** to choose a result, **Enter** to open it, or **Esc** to return to where you were.
- Right-click a terminal tab and choose **Pin tab** to keep it in the left strip while the other tabs scroll. Use **Rename tab** to give a session a custom name and **Reset tab name** to return to its profile name. Saved workspace layouts remember pins and custom names.
- SSH tab icons show whether a session is connecting, connected, retrying, disconnected, or waiting for your input. Hover over the tab for its status. In a split tab, the icon shows the SSH pane that needs the most attention.
- Click the pane you want to split, then use **Split right** or **Split down** beside the gear. Use the corresponding submenu under **▼** to choose the new pane’s profile.
- For a 2×2 grid, split right once. Click the left pane and split down, then click the right pane and split down.
- A theme-colored outline and status-bar accent mark the pane with keyboard focus. The status-bar accent also marks a focused pane that shows a warning border.
- Open **Pane actions** (**…**) in a pane’s status bar to split that pane, find or read its output, open the command library, toggle production warnings, or close it. SSH panes also offer SFTP and live health when available. Closing the last pane closes its tab. Choose **Reconnect** from the menu after a session ends or fails to start.
- Under **Settings > General > Default profile**, choose the shell or saved connection for new tabs and splits. **Use configured default** switches back to Command Prompt. A saved workspace takes precedence at startup.
- Open **Settings > General > Active tab animation** to preview **Fast line**, **Wave**, **Fire**, or **Lightning** and adjust their shared **Size** and **Speed**. **Apply** saves the effect and both slider values together. **Cancel** discards the preview.
- When tab animations are enabled, opening a tab ripples around **+**, a successful SSH reconnect pulses the tab border, and reordered tabs slide into place. **Off** and **Reduce motion** make tab interactions instant.

### Save and restore a workspace

Close the Relay window with the tabs you want to keep open. The next normal launch reopens the terminal tabs and Kubernetes dashboard from the last window you closed. Relay remembers the selected tab, order, names, pins, and splits in `%LOCALAPPDATA%\Relay\last-workspace.json`. Each shell or saved connection starts a fresh session.

Local and SSH panes reopen with recent output above the new prompt. Scroll up or use **Find** to see it. Relay saves up to 2,000 rows and 128 KiB of text per pane, with a 4 MiB workspace limit. The automatic workspace file contains that text, which may include sensitive output. Exported layouts contain only layout information. Relay saves plain text and starts fresh processes. If a pane is displaying a full-screen application on the alternate screen when Relay closes, that pane is skipped.

Under **Settings > General > Scrollback**, **Restore scrollback** controls saving and restoring that output. **Clear saved scrollback** removes the saved text immediately and leaves open panes, session logs, and the tab layout intact. Relay starts saving again after a restart if restoration is enabled.

Relay also saves the last reported local working directory for each pane. The built-in Command Prompt and PowerShell profiles report directory changes at the prompt. Other local shells can report Windows paths through OSC 7 or OSC 9;9. When a saved folder is unavailable, Relay uses the profile's usual starting directory.

SSH panes can reopen in a remote folder when a POSIX shell reported it through OSC 7. Relay connects and starts a fresh login shell in that folder. If the folder is missing, the shell opens in its default folder. Connections with custom login scripts use their existing startup sequence.

Opening a folder from Explorer or starting with `--directory`, `--split`, or `--workspace` leaves that automatic layout alone. To manage a separate layout manually, pass a workspace file from the repository root.

```bash
cargo run --locked -p relay -- --workspace layout.json
```

Use **Ctrl+Shift+S** or **Settings > SSH > Save workspace layout** to save. Launch with the same layout file to restore the tab order, selected tab, and split geometry. The layout starts fresh sessions using the saved profile IDs.

### Selection, search, and shortcuts

Double-click a word or filename to select it, or drag to select a range. Scroll with the mouse wheel. Use **Aa** for match case, **ab** for whole words, and `.*` for regular expressions. You can combine the three options. Search starts at the newest match and shows its position and the total count. Use **↑** or **Enter** for older matches and **↓** or **Shift+Enter** for newer ones. Navigation wraps at either end. Press **Esc** to clear highlights and return to the terminal.

| Action | Shortcut |
| --- | --- |
| Open or close the current tab | Ctrl+Shift+T / Ctrl+Shift+W |
| Split right or down | Ctrl+Shift+D / Ctrl+Alt+Shift+D |
| Close the selected pane | Ctrl+Alt+Shift+W |
| Open Connections | Ctrl+Shift+P |
| Open Quick switcher | Ctrl+Shift+K |
| Save workspace | Ctrl+Shift+S |
| Copy or paste | Ctrl+Shift+C / Ctrl+Shift+V |
| Find in scrollback | Ctrl+F or Ctrl+Shift+F |
| Increase, decrease, or reset font size | Ctrl+= / Ctrl+- / Ctrl+0 |
| Quit Relay | Ctrl+Shift+Q |

## Terminal commands and production warnings

- Start typing at a shell prompt to see a dim completion from recent commands and saved snippets. For example, run `kubectl get pods` normally, then type `kub` in the same pane. **Tab** inserts the visible suffix and **Enter** runs the command. **Esc** dismisses the suggestion. With no suggestion, Tab goes to the shell. Templates complete up to `{{value}}`. Inline completion requires an echoed ASCII prefix at the end of a recognized prompt and enough room on the current line.
- Choose **Pane actions > Command library** or press **Ctrl+Shift+Space**. Type a prefix and press **Tab** to complete the first match, or click a suggestion. **Insert** sends one line without pressing Enter. Review it in the shell before running it. **Esc** closes the box.
- Use **Save** for reusable snippets such as `kubectl get pods -n {{value}}`. Fill in **Value** before inserting. Substitution is literal, so quote arguments for your shell. Select a saved snippet to **Remove** it. Saved templates are plain text in `%LOCALAPPDATA%\Relay\snippets.json`. Keep secrets out of snippets. Autocomplete remembers up to 30 recent commands per connection across restarts. Open panes for the same connection share suggestions. Local shells are separated by profile and launch command. SSH and EC2 logins are separated by saved ID, host, port, username and jump hosts. An SSH command typed inside a local shell stays in that local shell's history. Choose **Clear history** in the command box to clear the current connection without removing snippets. Learned history is stored under `%LOCALAPPDATA%\Relay\CommandHistory` using Windows user-scoped DPAPI. Snippet inserts alone are not written to history. It learns from single-line commands echoed at a recognized prompt when you press Enter, regardless of exit status. Start a command with a space to exclude it. Likely credentials and destructive commands are filtered on a best-effort basis. Session recording is separate.
- **Guard** toggles production warnings per pane. Names and hostnames containing a separate `prod` or `production` segment enable **PROD** and a red border automatically. Enable it manually for IP addresses. Guard checks visible commands on Enter and warns on risky or multiline pastes. It can miss aliases, delayed shell echoes, and commands inside full-screen programs. Keep server permissions and approval controls in place.
- Standard Relay themes highlight log levels, IPv4 addresses, clock times and HTTP response codes on output rows. The cursor row and alternate-screen applications are skipped.

## Themes, fonts, and colors

- **Settings > General > Theme** previews the terminal background, text, cursor, and ANSI colors for nine themes. Choose a preview to apply and save the theme for Relay and panes using the default palette. The options include Midnight Ink, Evergreen, Graphite High Contrast, and Paper White.
- **Settings > General > Font** offers Cascadia Mono, JetBrains Mono, Hack, and Iosevka Fixed. **Font size** changes text size across open panes. The reset size is 14 px. See [bundled font licenses](LICENSE-FONTS).
- A profile’s `color_scheme` overrides that pane’s palette. Terminal programs supply ANSI color codes. For example, GNU `ls -l --color=auto` shows file-type colors and permission strings.

## SSH and EC2 connections

In **Settings → SSH**, set **SSH auto-reconnect** and **Reconnect attempts** (1–10). Turning it off cancels pending countdowns. The default is five retries after 2, 4, 8, 16 and 30 seconds. Further retries wait 30 seconds each. Authentication and host-key failures stop retries.

**Keep-alive** sets the idle interval for new SSH connections, including jump hosts. Choose **Off** to disable probes. **Missed probes** controls how many unanswered probes Relay allows before dropping the connection. Defaults are 30 seconds and three missed probes. Reconnect an existing shell to apply new keep-alive settings.

Use **Cancel retry** during the countdown or **Reconnect** to start manually from **Pane actions**. Closing the pane or exiting the shell stops automatic retries.

An automatic reconnect skips login scripts and never resends terminal input. To keep a remote process running across network interruptions, start it in a server-side session such as `tmux` and reattach after reconnecting.

Open **Settings > SSH > Add connection** and choose an option.

SSH and EC2 logins share the **Default** folder unless you assign them to a custom folder. Click the eye beside a folder to hide it when empty in Connections and the terminal launcher. Click the folder’s crossed-out eye at the bottom of Connections to show it again. Saving a login in the folder brings it back automatically.

Click **New folder**, enter a name, and click **Create**. Open a saved connection’s **⋯** menu and choose **Move to folder** to file it there or return it to its default group. Custom folders also appear under **▼** in the terminal launcher and its split menus.

Open a custom folder’s **⋯** menu to rename or delete it. Deleting a folder returns its connections to **Default** in Connections and the terminal launcher.

Use **Save to folder** in either login form to choose **Default** or a custom folder before saving.

| Option | How to use it |
| --- | --- |
| **Add SSH login** | Enter a name, host, port, and username. Choose password, a key file, SSH agent, or keyboard-interactive authentication as available in the editor. Saved credentials go into Windows Credential Manager. |
| **Add EC2 login** | Choose Ubuntu, Amazon Linux, or Debian to fill in the username. Enter a reachable host and choose the SSH private key. When opening the saved profile, you can enter a new address or leave it blank to use the saved address. |
| **Import OpenSSH config** | Choose a trusted OpenSSH configuration file to import named host aliases and supported defaults, keys, and routes. Review any shell-based proxy commands before saving. |

Use a verified fingerprint or a trusted OpenSSH `known_hosts` file when available. For an unknown host, Relay displays the server address, key algorithm and SHA256 fingerprint before authentication. Choose Trust once, Trust & Save, or Cancel; Relay rejects changes to saved keys. Use **Advanced settings** for jump hosts, Pageant, agent forwarding, keyboard-interactive prompts, and connection reuse. Select a saved connection in the launcher to open it. The connection’s action menu lets you edit or remove it.

### Broadcast a command to SSH sessions

Open the SSH sessions you want to use, then choose **Settings → SSH → Broadcast**. Check the sessions you want to target, enter one command, and press **Enter** to send it to the checked sessions. Each selected pane gets a result column with its exit status and selectable output. Scroll horizontally to see more columns.

Relay runs each command in a separate, non-interactive SSH channel using the remote account's default shell. The command has no access to the pane's current working directory or variables set in its interactive shell. A run can target up to 16 panes, with up to four commands running concurrently. Each command has a 30-second execution timeout and a 32 KiB capture limit per output stream. Results arrive as each command finishes.

### Check Linux host health

Choose **Pane actions > Show live health** in a connected Linux SSH pane. The status bar shows health metrics beside the SSH login. Hover over the metrics to read the full line in a narrow pane. Relay shows CPU utilization, one-minute load average, memory, root disk usage, download and upload rates across the remote host’s non-loopback interfaces, and uptime. CPU and network rates appear after two samples. Relay samples every three seconds while the panel is open. **Hide live health**, leaving the terminal tab, or disconnecting stops refreshes. The host needs `/proc`, `awk`, and `df`.

## Port forwarding

Open **Settings → SSH → Tunnels** and select a connected session, then enter a remote host, local port, and destination port. In **Settings → Kubernetes port forwarding**, choose a **Context**, **Namespace**, and **Service** using the configured kubectl and kubeconfig. You can also type a resource such as `pod/example` or `service/api`. Selecting a service fills its first TCP service port. If it has multiple TCP ports, use **Service ports** to choose one. Enter your local port, click **Start**, and wait for **Active**. To forward another service in the same namespace, choose it from the **Service** menu and use a different local port. Click **Stop** to release a listener.

SSH forwards use the selected connection and stop when that connection ends. Kubernetes forwards stop when their kubectl process exits. Both bind only to `127.0.0.1` and are recreated manually after restarting Relay.

## Browse and transfer files with SFTP

1. In a connected SSH pane, choose **Pane actions > Show SFTP files** to open the drawer. Use the breadcrumbs or remote path field to navigate, and drag the drawer’s left edge to resize it.
2. Click **Upload files** or **Upload folders**, drop items from Explorer, or use **Upload copied files** after copying them in Explorer.
3. Right-click a remote entry to download, rename, delete, or copy its remote path. Use **Prepare for Explorer drag** to stage items for dragging or copying to Explorer. A direct drag starts after Relay downloads the item to a temporary location.
4. Turn on **Follow CWD** to track the shell directory when the remote shell reports it through OSC 7.

**Transfers** opens the tray for this SFTP pane. It opens automatically when an upload or download starts and shows current-file progress and recent results. Use **Cancel** to stop a transfer or **Retry** to try a failed or cancelled transfer again. A retry skips items already saved by that transfer. Choose **Open remote folder** for uploads or **Open in Explorer** for downloads to go to their destinations.

Folders, symbolic links, and executables use distinct colors. Symbolic permissions appear when the server supplies them. Transfers preserve existing destination files. Folder downloads skip symbolic links and special files.

## Kubernetes

1. Open **Settings → Kubernetes dashboard**. If Relay cannot find `kubectl.exe`, use the gear in the Kubernetes tab to choose it.
2. Use **+ Add kubeconfig** to select configuration files and **Kubernetes settings → Reload contexts** to reload contexts. If you leave the file list empty, Relay uses the configuration that `kubectl` normally loads.
3. Select one or more contexts. Choose **Quick health** or a built-in check from **Presets**. For a read-only command, enter arguments such as `get namespaces` after the displayed `kubectl` prefix. Press **Tab** to accept a typo suggestion and **Enter** in the command box to run it. Save recurring read-only commands with **Presets > New preset**.
4. Open the **Kubernetes settings** gear beside the run timing. Choose **Grid** to wrap result boxes into two columns and scroll down for more. Narrow windows use one column. Choose **Side by side** for a single row with horizontal scrolling, or **Single context** for tabs. Command output is visible by default. Use a cluster’s chevron to collapse or expand its panel. Relay remembers your layout and **Resize columns** setting across restarts. **Resize columns** is enabled by default in **Side by side**. Drag the right edge of any open result. Other columns keep their widths. Turn resizing off to restore automatic widths. Each context has an **Open session log** button when recording is enabled. Retries append to that context’s file. **History** lets you return to an earlier run, and **Stop** cancels a running batch.
5. Click **Terminal** beside a context to open a shell for that context.

### Auto-refresh Kubernetes checks

Run a check, then enable **Auto-refresh** from the Kubernetes gear menu. Set **Refresh interval** to 5, 10, 30, or 60 seconds. The toggle starts off and the default interval is 30 seconds. Relay waits for the previous check to finish and replaces the visible results without adding history entries or transcripts for automatic updates.

Auto-refresh runs only while the Kubernetes dashboard is selected and visible. It pauses in Live logs, while changing contexts, and when you leave the dashboard. If you change the selected contexts, run the check once for that selection to resume automatic updates.

### Browse Kubernetes resources

Open **Resources** in the Kubernetes toolbar. Select one or more contexts and choose a resource kind. Click **List** to see the resources. For namespaced resources, leave **Namespace** empty to list across all namespaces. To inspect an item, enter its name and namespace and click **Describe** or **YAML**. Results use the current display mode and the existing run history.

### Follow pod logs across contexts

Check one or more contexts in the Kubernetes sidebar and click **Live logs**. Enter a namespace if needed, then click **Find pods**. Filter by context, pod name, or container and choose a container from the **Pods** menu to follow it. Up to six streams appear side by side. Click **Stop** to stop one stream and keep its visible output, then **Remove** to free the slot. **Close logs** stops all streams.

Relay starts with the last 100 lines from each container and retains up to 64 KiB per stream in memory. The log viewer uses read-only `kubectl logs` requests and does not write a separate session transcript.

## Session transcripts

Use **Settings > General > Open session logs** to find the `git`, `powershell`, `ssh`, and `kubernetes` folders under `%LOCALAPPDATA%\Relay\session-logs`. These folders are created as new sessions are recorded. Tabs, splits, and reconnects get separate files. Transcripts include echoed commands and visible output, so any sensitive values printed on screen can appear in the file.

## Concurrency and measurement

Relay reads from ConPTY on a background thread, coalesces UI updates, and paints the visible grid with GPUI. The scrollback burst fixture measures terminal-core drain time and parsing separately from UI frame timing. See the [evidence pack](CODEX-EVIDENCE.md#observed-checks-and-limits) for local results and their limits.

```powershell
cargo run --release --locked -p relay --example burst --features terminal-diagnostics
```

The viewport projection benchmark compares full-grid projection with the cached-row path using identical synthetic terminal edits and alternating display buffers. It checks every result against the full grid and reports elapsed projection time and rows processed. It is deliberately opt-in, not a timing threshold in CI:

```powershell
cargo test --locked --workspace terminal_projection_benchmark -- --ignored --nocapture
```

On the local Windows debug build (2026-12-30), the 2,000-frame sparse fixture at 160 by 48 cells projected 2,094 rows instead of 96,000. Full projection took 5,054.59 ms and cached projection took 192.77 ms in that single paired run. Each cached frame matched the full reference.

This isolates CPU-side viewport projection. It does not measure GPU drawing, startup, keyboard-to-screen latency, or performance of a remote SSH connection. For comparable timings, use the same machine, profile, and grid dimensions; release-mode results can be obtained by adding `--release` before the test filter.

### Interactive Windows workload

Run on an awake, unlocked Windows desktop with Relay's benchmark window visible. Keep other builds and heavy applications idle while collecting a baseline.

```powershell
cargo test --locked --release -p relay windows_mixed_workload_benchmark -- --ignored --nocapture --test-threads=1
```

Relay opens ten live tabs, including a local split and a loopback SSH tab with the SFTP drawer. The benchmark runs idle, colored ConPTY output, a paced 24 MiB SFTP upload, and both workloads together. Each phase reports median, p95, and maximum latency for 40 key echoes, 80 tab switches, and 40 split resizes. Both transfer phases verify that the upload was active during sampling and that the server received the complete file.

Timing starts when the fixture dispatches a GPUI input event. It ends when the terminal grid paints the echoed key, the destination tab paints its grid, or the resized local grid paints with its new column count. The numbers exclude native input delivery and GPU presentation. Use the same machine and display settings when comparing results. The benchmark is opt-in and has no latency threshold in CI.

Two Windows x64 release runs on Intel UHD Graphics 620 at 60 Hz and 125% scaling recorded these p95 ranges in milliseconds.

| Workload | Key echo | Tab switch | Split resize |
| --- | ---: | ---: | ---: |
| Idle | 33.1–33.7 | 17.4–17.5 | 50.7–51.1 |
| Output only | 31.5–32.4 | 16.4–16.5 | 49.4–49.5 |
| SFTP only | 31.9–32.0 | 17.7–17.9 | 50.3–50.7 |
| Output and SFTP | 31.8–41.4 | 16.7–18.2 | 49.3–49.8 |

Split resize was the slowest interaction in every phase. The first mixed run showed a longer key-echo tail that the second run did not reproduce. About 3.1 MiB of each upload transferred during the timed samples, and both runs verified the full files afterward. An earlier attempt recorded roughly 250 ms between Windows compositor frames and could not keep the upload active across the sample window. The table uses the two completed runs at the normal display cadence.

#### Split resize profile

The benchmark also reports resize stage timings. In the instrumented idle baseline, the median drag-to-layout time was 15.86 ms, the PTY and grid resize took 0.04 ms, and the completed resize waited 16.45 ms for the next render to queue a snapshot. The snapshot took 0.05 ms from queueing to completion, then waited 17.41 ms for paint.

Relay now queues the snapshot when the resize worker completes. In the follow-up profile, the idle median wait from resize completion to snapshot queueing fell to 2.19 ms. Both optimized runs used the same desktop, workload, and paint endpoint.

| Workload | Before p95 (ms) | After p95 across two runs (ms) |
| --- | ---: | ---: |
| Idle | 51.55 | 33.88–35.52 |
| Output only | 49.40 | 32.19–35.25 |
| SFTP only | 50.50 | 33.33–34.25 |
| Output and SFTP | 49.72 | 32.13–33.17 |

One idle resize in the follow-up run took 116.97 ms.

### Session scaling

The opt-in session scaling benchmarks open 1, 10 and 50 live terminals at 80 by 24 cells with a configured 5,000-line history. The SSH fixture compares independently authenticated transports with channels on a single shared transport, verifies the transport count, and checks input/output on every channel.

```powershell
cargo test --locked -p relay session_scaling_benchmark -- --ignored --nocapture --test-threads=1
```

Each batch reports time to open the sessions, batch input/output round-trip time, private committed memory, working set, thread count, and CPU time over a one-second idle interval (as a percentage of one logical core). Memory and CPU refer to the test process, not ConPTY child processes, and SSH measurements include the in-process loopback server. These are terminal-core measurements rather than GPUI startup, GPU, WAN latency, or production SSH server capacity. The tests use disposable shells, a temporary key and a pinned loopback host key. Timing is observational, not a CI threshold.

The SSH connection pool uses direct lookup for live shared transports and sweeps expired entries as the pool grows, rather than scanning every entry on every connection request.

```powershell
cargo test --locked -p relay ssh_pool_lookup_benchmark -- --ignored --nocapture
```

That synthetic lookup benchmark compares the previous full-map sweep with the current lookup path for 10,000 hits against 50 and 500 live pool entries. It excludes network I/O and authentication.

Observed on the local Windows debug build (2026-12-30), with a release compilation running concurrently:

| Sessions | Local ConPTY ready | Separate SSH ready | Shared SSH ready |
| ---: | ---: | ---: | ---: |
| 1 | 1,031.6 ms | 81.2 ms | 58.1 ms |
| 10 | 2,098.0 ms | 516.5 ms | 88.2 ms |
| 50 | 9,607.4 ms | 2,197.3 ms | 245.6 ms |

All sessions returned their expected input/output markers and exited. At 50 sessions, the ConPTY test reported a 112.34 MiB private-memory delta and 150 added threads; shared SSH reported a 94.12 MiB delta and 100 added threads. No process CPU time was recorded during the sampled one-second idle windows. This identifies per-session thread and memory overhead as a candidate for future profiling, not a guarantee of idle CPU usage in the desktop application.

Two runs of the 10,000-hit SSH pool benchmark measured 77.90–94.89 ms for the previous path and 35.31–38.31 ms for direct lookup with 50 live entries. At 500 live entries, the respective ranges were 409.11–732.06 ms and 25.06–41.19 ms.

SSH shell input now uses a single bounded, asynchronous 64-entry queue. SSH output is processed in order by up to four shared blocking parser jobs, each coalescing available packets into 8 KiB parse chunks and yielding the worker after a bounded batch. The SSH runtime does not perform the synchronous transcript writes or acquire terminal grid locks during parsing. Idle SSH shells no longer own reader or writer threads. ConPTY, serial and Telnet retain their blocking I/O paths.

The follow-up Windows debug benchmark (2026-12-30), run without a concurrent release compilation, verified all 1, 10 and 50 SSH session batches. For 50 shared SSH shells:

| Metric | Previous run | Shared parser pool |
| --- | ---: | ---: |
| Test-process threads, including fixture server | 111 | 17 |
| Added threads during the 50-session batch | 100 | 0 |
| Private committed memory | 117.16 MiB | 112.96 MiB |
| Private committed memory delta | +94.12 MiB | +91.08 MiB |
| All shells opened | 245.6 ms | 97.7 ms |
| All echo markers received | 789.0 ms | 16.1 ms |

The earlier timing run competed with release compilation, so the timing figures are observations, not a controlled speedup measurement. The thread count confirms removal of the two dedicated SSH I/O threads per session. That revision's session memory was largely dominated by the pinned `vte 0.15.0` parser's eager 2 MiB synchronized-update buffer per processor. No parser dependency was modified in that round.

The follow-up ConPTY benchmark also verified and closed all 1, 10 and 50 shells. Its 50-session batch reported 155 total test-process threads and 117.42 MiB private committed memory; reducing local terminal thread and allocation overhead remains separate work.

The [local VTE patch](vendor/vte/PATCHES.md) subsequently made synchronized-update allocations demand-driven, retaining at most 64 KiB of reusable capacity after completion and releasing larger buffers. The existing 2 MiB update-size limit and synchronized rendering behavior remain unchanged.

Paired Windows debug test-process private memory measurements (2026-12-30, neither run competing with a release compilation):

| Sessions | Local before | Local after | Shared SSH before | Shared SSH after |
| ---: | ---: | ---: | ---: | ---: |
| 1 | 5.58 MiB | 3.59 MiB | 7.13 MiB | 5.04 MiB |
| 10 | 26.27 MiB | 6.23 MiB | 26.72 MiB | 6.53 MiB |
| 50 | 117.45 MiB | 17.18 MiB | 112.80 MiB | 11.96 MiB |

Individual SSH transports at 50 sessions also dropped from 120.47 MiB to 19.67 MiB. All sessions returned their expected markers and exited cleanly. Working sets changed little because the previous eager allocation was largely untouched. These are private committed bytes of the test process, not the resident RAM of the full desktop app or its subprocesses. Sequential batches can retain some allocations from earlier batches.

The next ConPTY change replaces dedicated process-exit wait threads with one-shot Windows thread-pool waits. The callback retains the child handle until the wait is disarmed, then closes the pseudoconsole outside the master lock so the existing reader can drain final output. A dedicated waiter remains as a fallback if native registration is unavailable; the blocking read and write paths are unchanged.

Paired Windows debug benchmarks (2026-12-30, with the VTE patch in both builds):

| Sessions | Total threads before | Total threads after | Added threads before → after | Private memory before → after |
| ---: | ---: | ---: | ---: | ---: |
| 1 | 8 | 7 | 3 → 2 | 3.58 → 3.52 MiB |
| 10 | 35 | 27 | 30 → 20 | 6.23 → 5.76 MiB |
| 50 | 155 | 108 | 150 → 100 | 17.22 → 15.03 MiB |

Every shell completed the input/output round trip and exited. The Windows pool can retain a few shared threads from preceding batches, which explains why the total process thread count has a different baseline. At that stage, each active local terminal still used dedicated reader and writer threads. These figures exclude the shell and pseudoconsole subprocesses.

```powershell
cargo test --locked -p vte --lib
cargo test --locked -p relay session_scaling_benchmark -- --ignored --nocapture --test-threads=1
```

Local ConPTY input now uses a shared blocking writer pool. Each session awaits completion of its current write before dequeuing the next input. A stalled pipe occupies one worker, and the pool can start more workers up to Tokio's limit of 512. The blocked-write test verifies that a second session completes its writes while the first is stalled, and that the first session's bytes arrive in order once it resumes.

The local Windows debug rerun on 2026-12-30 passed every input/output marker and confirmed every shell exited. The benchmark samples threads again at three seconds, after idle writer workers have had time to retire.

| Sessions | Ready | Batch round trip | Private memory at 1 s | Process threads at 1 s | Process threads at 3 s |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 89.3 ms | 16.2 ms | 3.56 MiB | 8 | 7 |
| 10 | 212.3 ms | 16.7 ms | 5.66 MiB | 25 | 18 |
| 50 | 1,063.9 ms | 37.1 ms | 12.79 MiB | 67 | 63 |

The 50-shell batch recorded a 23.19 MiB working set and 0.00% process CPU over the one-second idle sample. The earlier dedicated-writer run above recorded 108 process threads at one second. These figures come from separate runs.

```powershell
cargo test --locked -p relay local_session_scaling_benchmark -- --ignored --nocapture --test-threads=1
```

Windows ConPTY output now comes through a local named pipe. ConPTY writes to its synchronous end, and one shared Tokio runtime handles overlapped reads on Relay's end. Each session feeds the existing parser through a bounded queue in byte order. Process exit closes the pseudoconsole separately, so Relay can keep reading until pipe EOF and finish parsing the queued bytes before marking the terminal ended. [Microsoft's ConPTY shutdown documentation](https://learn.microsoft.com/en-us/windows/console/closepseudoconsole)

The Windows debug benchmark on 2026-12-30 passed all 1, 10, and 50 session batches. The updated fixture checks a final marker after each shell exits, and a separate test verifies a 1,500-line burst reaches the transcript in order. The 50-session measurements use the same sampling intervals in both runs. The new marker is sent after the timed samples.

| 50-shell measurement | Dedicated readers | Shared async reads |
| --- | ---: | ---: |
| Relay test-process threads at 1 s idle | 71 | 25 |
| Relay test-process threads at 3 s idle | 63 | 14 |
| Private committed memory at 1 s idle | 13.22 MiB | 10.93 MiB |
| Working set at 1 s idle | 23.51 MiB | 22.98 MiB |
| Time until all shells were ready | 1,471.5 ms | 1,287.6 ms |
| Batch input/output round trip | 33.4 ms | 40.6 ms |

Both runs recorded 0.00% test-process CPU during the one-second idle sample. The timings are single-run observations. The thread totals include shared workers, which can retire between samples.
