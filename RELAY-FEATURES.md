# Relay features and how to use them

Relay is a native Windows terminal for local shells, remote connections, and Kubernetes checks. See the [README](README.md#download-and-run-from-source-on-windows) for installation, source builds, and executable paths.

## Tabs and panes

Use **Search settings** in the Settings tab to find an option by name or keyword. Click a result or press **Enter** to jump to the first match. **Connections** shows saved logins and their editor in the workspace. Drag the divider to resize the saved list or the Connections panel opened beside the terminal. On a narrow panel, the editor takes the place of the list until you save or cancel.

- Click **+** to open the default profile. Use **▼** to browse **Local shells**, your **Default** and custom connection folders, and **Kubernetes**. **Open tabs** lets you switch between tabs, and you can drag tabs to reorder them.
- Click the pane you want to split, then use **Split right** or **Split down** beside the gear. Use the corresponding submenu under **▼** to choose the new pane’s profile.
- For a 2×2 grid, split right once. Click the left pane and split down, then click the right pane and split down.
- Click **×** in the pane’s status bar to close it. Closing the last pane closes its tab. If the session exits or fails to start, use **Reconnect** to open a fresh session with the same profile.
- Under **Settings > Terminal > Default profile**, choose the shell or saved connection for new tabs and splits. **Use configured default** switches back to Command Prompt. A saved workspace takes precedence at startup.
- Open **Settings > Appearance > Active tab animation** to preview **Fast line**, **Wave**, **Fire**, or **Lightning** and adjust their shared **Size** and **Speed**. **Apply** saves the effect and both slider values together. **Cancel** discards the preview.
- When tab animations are enabled, opening a tab ripples around **+**, a successful SSH reconnect pulses the tab border, and reordered tabs slide into place. **Off** and **Reduce motion** make tab interactions instant.

### Save and restore a workspace

From the repository root, pass a workspace file.

```bash
cargo run --locked -p relay -- --workspace layout.json
```

Use **Ctrl+Shift+S** or **Settings > Connections > Save workspace layout** to save. Launch with the same layout file to restore the tab order, selected tab, and split geometry. The layout starts fresh sessions using the saved profile IDs.

### Selection, search, and shortcuts

Double-click a word or filename to select it, or drag to select a range. Scroll with the mouse wheel. In search, press **Enter** to jump to the newest matching row and **Esc** to return to the terminal.

| Action | Shortcut |
| --- | --- |
| Open or close the current tab | Ctrl+Shift+T / Ctrl+Shift+W |
| Split right or down | Ctrl+Shift+D / Ctrl+Alt+Shift+D |
| Close the selected pane | Ctrl+Alt+Shift+W |
| Open Connections | Ctrl+Shift+P |
| Save workspace | Ctrl+Shift+S |
| Copy or paste | Ctrl+Shift+C / Ctrl+Shift+V |
| Find in scrollback | Ctrl+F or Ctrl+Shift+F |
| Increase, decrease, or reset font size | Ctrl+= / Ctrl+- / Ctrl+0 |
| Quit Relay | Ctrl+Shift+Q |

## Terminal commands and production warnings

- Start typing at a shell prompt to see a dim completion from recent commands and saved snippets. For example, run `kubectl get pods` normally, then type `kub` in the same pane. **Tab** inserts the visible suffix and **Enter** runs the command. **Esc** dismisses the suggestion. With no suggestion, Tab goes to the shell. Templates complete up to `{{value}}`. Inline completion requires an echoed ASCII prefix at the end of a recognized prompt and enough room on the current line.
- Click the terminal icon in the pane status bar or press **Ctrl+Shift+Space**. Type a prefix and press **Tab** to complete the first match, or click a suggestion. **Insert** sends one line without pressing Enter. Review it in the shell before running it. **Esc** closes the box.
- Use **Save** for reusable snippets such as `kubectl get pods -n {{value}}`. Fill in **Value** before inserting. Substitution is literal, so quote arguments for your shell. Select a saved snippet to **Remove** it. Saved templates are plain text in `%LOCALAPPDATA%\Relay\snippets.json`. Keep secrets out of snippets. Autocomplete remembers up to 30 recent commands per connection across restarts. Open panes for the same connection share suggestions. Local shells are separated by profile and launch command. SSH and EC2 logins are separated by saved ID, host, port, username and jump hosts. An SSH command typed inside a local shell stays in that local shell's history. Choose **Clear history** in the command box to clear the current connection without removing snippets. Learned history is stored under `%LOCALAPPDATA%\Relay\CommandHistory` using Windows user-scoped DPAPI. Snippet inserts alone are not written to history. It learns from single-line commands echoed at a recognized prompt when you press Enter, regardless of exit status. Start a command with a space to exclude it. Likely credentials and destructive commands are filtered on a best-effort basis. Session recording is separate.
- **Guard** toggles production warnings per pane. Names and hostnames containing a separate `prod` or `production` segment enable **PROD** and a red border automatically. Enable it manually for IP addresses. Guard checks visible commands on Enter and warns on risky or multiline pastes. It can miss aliases, delayed shell echoes, and commands inside full-screen programs. Keep server permissions and approval controls in place.
- Standard Relay themes highlight log levels, IPv4 addresses, clock times and HTTP response codes on output rows. The cursor row and alternate-screen applications are skipped.

## Themes, fonts, and colors

- **Settings > Appearance > Theme** offers Dracula Default, GitHub Dark, Gruvbox Light, Miasma Default, and Tomorrow Default. The chosen theme updates the window bars and panes that use the default palette.
- **Settings > Terminal > Font** offers Cascadia Mono, JetBrains Mono, Hack, and Iosevka Fixed. **Font size** changes text size across open panes. The reset size is 14 px. See [bundled font licenses](LICENSE-FONTS).
- A profile’s `color_scheme` overrides that pane’s palette. Terminal programs supply ANSI color codes. For example, GNU `ls -l --color=auto` shows file-type colors and permission strings.

## SSH and EC2 connections

Open **Settings > Connections > Add connection** and choose an option.

SSH and EC2 logins share the **Default** folder unless you assign them to a custom folder. Click the eye beside a folder to hide it when empty in Connections and the terminal launcher. Click the folder’s crossed-out eye at the bottom of Connections to show it again. Saving a login in the folder brings it back automatically.

Click **New folder**, enter a name, and click **Create**. Open a saved connection’s **⋯** menu and choose **Move to folder** to file it there or return it to its default group. Custom folders also appear under **▼** in the terminal launcher and its split menus.

Open a custom folder’s **⋯** menu to rename or delete it. Deleting a folder returns its connections to **Default** in Connections and the terminal launcher.

Use **Save to folder** in either login form to choose **Default** or a custom folder before saving.

| Option | How to use it |
| --- | --- |
| **Add SSH login** | Enter a name, host, port, and username. Choose password, a key file, SSH agent, or keyboard-interactive authentication as available in the editor. Saved credentials go into Windows Credential Manager. |
| **Add EC2 login** | Choose Ubuntu, Amazon Linux, or Debian to fill in the username. Enter a reachable host and choose the SSH private key. When opening the saved profile, you can enter a new address or leave it blank to use the saved address. |
| **Import OpenSSH config** | Choose a trusted OpenSSH configuration file to import named host aliases and supported defaults, keys, and routes. Review any shell-based proxy commands before saving. |

Use a verified fingerprint or a trusted OpenSSH `known_hosts` file when available. With Trust on First Use, Relay records the first host key and rejects later key changes. Use **Advanced settings** for jump hosts, Pageant, agent forwarding, keyboard-interactive prompts, and connection reuse. Select a saved connection in the launcher to open it. The connection’s action menu lets you edit or remove it.

### Broadcast a command to SSH sessions

Open the SSH sessions you want to use, then choose **Settings → Connections → SSH broadcast**. Check the sessions you want to target, enter one command, and press **Enter** to send it to the checked sessions. Each selected pane gets a result column with its exit status and selectable output. Scroll horizontally to see more columns.

Relay runs each command in a separate, non-interactive SSH channel using the remote account's default shell. The command has no access to the pane's current working directory or variables set in its interactive shell. A run can target up to 16 panes, with up to four commands running concurrently. Each command has a 30-second execution timeout and a 32 KiB capture limit per output stream. Results arrive as each command finishes.

### Check Linux host health

Click **Health** in a connected Linux SSH pane. The status bar shows health metrics beside the SSH login. Hover over the metrics to read the full line in a narrow pane. Relay shows CPU utilization, one-minute load average, memory, root disk usage, download and upload rates across the remote host’s non-loopback interfaces, and uptime. CPU and network rates appear after two samples. Relay samples every three seconds while the panel is open. **Hide Health**, leaving the terminal tab, or disconnecting stops refreshes. The host needs `/proc`, `awk`, and `df`.

## Port forwarding

Open **Settings → Connections → Port forwards**. Choose **SSH tunnel** and select a connected session, then enter a remote host, local port, and destination port. For **Kubernetes**, choose a **Context**, **Namespace**, and **Service** using the configured kubectl and kubeconfig. You can also type a resource such as `pod/example` or `service/api`. Selecting a service fills its first TCP service port. If it has multiple TCP ports, use **Service ports** to choose one. Enter your local port, click **Start**, and wait for **Active**. To forward another service in the same namespace, choose it from the **Service** menu and use a different local port. Click **Stop** to release a listener.

SSH forwards use the selected connection and stop when that connection ends. Kubernetes forwards stop when their kubectl process exits. Both bind only to `127.0.0.1` and are recreated manually after restarting Relay.

## Browse and transfer files with SFTP

1. In a connected SSH pane, click the folder icon to open the drawer. Use the breadcrumbs or remote path field to navigate, and drag the drawer’s left edge to resize it.
2. Click **Upload files** or **Upload folders**, drop items from Explorer, or use **Upload copied files** after copying them in Explorer.
3. Right-click a remote entry to download, rename, delete, or copy its remote path. Use **Prepare for Explorer drag** to stage items for dragging or copying to Explorer. A direct drag starts after Relay downloads the item to a temporary location.
4. Turn on **Follow CWD** to track the shell directory when the remote shell reports it through OSC 7.

Folders, symbolic links, and executables use distinct colors. Symbolic permissions appear when the server supplies them. Transfers preserve existing destination files. Folder downloads skip symbolic links and special files.

## Kubernetes

1. Open **▼ > Kubernetes > Open dashboard**. If Relay cannot find `kubectl.exe`, use the gear in the Kubernetes tab to choose it.
2. Use **+ Add kubeconfig** to select configuration files and **Refresh** to reload contexts. If you leave the file list empty, Relay uses the configuration that `kubectl` normally loads.
3. Select one or more contexts. Choose **Quick health** or a built-in check from **Presets**. For a read-only command, enter arguments such as `get namespaces` after the displayed `kubectl` prefix. Press **Tab** to accept a typo suggestion and **Enter** in the command box to run it. Save recurring read-only commands with **Presets > New preset**.
4. Open the **Kubernetes settings** gear beside **Refresh**. Choose **Grid** to wrap result boxes into two columns and scroll down for more. Narrow windows use one column. Choose **Side by side** for a single row with horizontal scrolling, or **Single context** for tabs. Output starts collapsed into a compact card on the left. Use its chevron to open it, or click the eye beside the gear to show or hide all output. Relay remembers your layout and **Resize columns** setting across restarts. **Resize columns** is enabled by default in **Side by side**. Drag the right edge of any open result. Other columns keep their widths. Turn resizing off to restore automatic widths. In **Single context**, the eye beside the gear toggles only the active context’s output. Each context has an **Open session log** button when recording is enabled. Retries append to that context’s file. **History** lets you return to an earlier run, and **Stop** cancels a running batch.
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

Use **Settings > Session logs > Open session logs** to find the `git`, `powershell`, `ssh`, and `kubernetes` folders under `%LOCALAPPDATA%\Relay\session-logs`. These folders are created as new sessions are recorded. Tabs, splits, and reconnects get separate files. Transcripts include echoed commands and visible output, so any sensitive values printed on screen can appear in the file.

## Concurrency and measurement

Relay reads from ConPTY on a background thread, coalesces UI updates, and paints the visible grid with GPUI. The scrollback burst fixture measures terminal-core drain time and parsing separately from UI frame timing. See the [evidence pack](CODEX-EVIDENCE.md#observed-checks-and-limits) for local results and their limits.

```powershell
cargo run --release --locked -p relay --example burst
```
