# Relay terminal guide

Relay uses GPUI Kit 0.13.0, GPUI Component 0.13.0, and `gpui-pre` 0.3.16 with the Direct3D 11 Windows backend.

The repository root contains the Cargo workspace manifest and shared lockfile. The application lives in `terminal/app` and uses `terminal/terminal-core` for ConPTY, VT parsing, and up to 25,000 lines of scrollback.

## Run on Windows

Use the x64 Windows MSVC Rust toolchain, Visual Studio C++ build tools, and a Windows SDK. Run the commands in this guide from the repository root.

```powershell
cargo run --locked -p relay
```

For a release build and the optional split-pane and smoke-test launches, use the executable under the root `target/` directory.

```powershell
cargo build --release --locked -p relay
& target/release/relay.exe
& target/release/relay.exe --split
# Validate the ConPTY-to-GPUI paint path and then exit.
& target/release/relay.exe --smoke
```

On Windows, the smoke run prints the Direct3D 11 adapter selected by GPUI and whether DXGI reports it as software-emulated.

Relay uses a dark theme, Cascadia Mono, and GPUI Kit icons. Tabs share one top strip, and splits stay inside the active tab. Set a profile's color_scheme to override its terminal palette.

The app opens **cmd** (Command Prompt) by default. A single click focuses the pane and clears any selection. Double-click a word or filename to select it, or drag across cells to select a range. Use **Ctrl+Shift+C** to copy or **Ctrl+Shift+V** to paste. The cursor blinks by default in the focused pane of the active window and reappears immediately when you type. Terminal programs can request a steady cursor or change its shape.

**Ctrl+F** or **Ctrl+Shift+F** opens scrollback search. **Enter** goes to the newest matching row, and **Esc** returns focus to the terminal. The wheel scrolls history. **Ctrl+Shift+W** closes the current tab, and **Ctrl+Shift+Q** quits.

To check cursor and selection behavior after a change, launch the app with `cargo run`. Wait for the cursor to blink at the prompt, type a character, then click a blank cell. The cursor should return immediately when you type, and clicking should leave the cursor at the prompt without highlighting the clicked cell. Drag across text and copy it to verify selection still works.

Choose **Settings > Default profile** to select the shell or saved connection Relay opens at startup and when you use the new tab or split controls. **Use configured default** restores the profile file's default. If Relay restores a saved workspace, it opens that layout first.

## Workspace and connection profiles

Use the shared tab strip to add, close, or reorder tabs. The split controls divide the focused pane inside the current tab. **Ctrl+Shift+T**, **Ctrl+Shift+D**, and **Ctrl+Alt+Shift+D** perform the same operations. Use the terminal icon beside **+** to launch **cmd**, Windows PowerShell, installed PowerShell 7 or **git** (Git Bash), and saved hosts. Recently used profiles appear first in the launcher. The **Split right** and **Split down** submenus let you choose a different shell for the new pane. Click **×** in the pane’s bottom status bar or press **Ctrl+Alt+Shift+W** to close that pane. Closing the last pane closes its tab. Drag open space in the tab strip to move the window. **Ctrl+Shift+P** opens **Connections**, and **Esc** closes it. The status bar shows the current profile, grid dimensions, and UTF-8 encoding. In a connected SSH pane, the floating folder icon at the top right toggles SFTP. The toolbar chevron lists all open tabs.

```powershell
cargo run --locked -p relay -- --profiles profiles.toml --workspace layout.json
```

**Ctrl+Shift+S** saves the dock layout to the path passed to `--workspace`. Launch with the same file to restore the split geometry, tab order, and selected tabs. Restoring starts new sessions using the saved profile IDs. The layout file stores profile IDs and geometry. It does not store process state, credentials, or scrollback.

Pass a TOML or YAML file to `--profiles`. Valid edits become available in the drawer and new tabs. An invalid edit displays an error and retains the last valid profiles. Existing sessions keep their launch configuration.

```toml
default_profile = "local"

[[profiles]]
id = "local"
name = "cmd"
[profiles.transport]
type = "local"
command = "cmd.exe"
args = ["/d"]

[[profiles]]
id = "ssh"
name = "SSH"
[profiles.transport]
type = "ssh"
host = "host.example"
user = "user"
port = 22
# Replace the illustrative fingerprint with the server's verified fingerprint.
host_key_sha256 = "SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
identity_file = "keys/id_ed25519"

[[profiles.transport.local_forwards]]
listen_port = 8080
target_host = "127.0.0.1"
target_port = 80

[[profiles.transport.remote_forwards]]
listen_port = 9080
target_port = 8000

[[profiles]]
id = "telnet"
name = "Telnet"
[profiles.transport]
type = "telnet"
host = "127.0.0.1"
port = 2323

[[profiles]]
id = "serial"
name = "Serial"
[profiles.transport]
type = "serial"
port = "COM3"
baud_rate = 115200
```

Local profiles can set `cwd` and `env`. All profiles can set `scrollback` (5,000 by default, up to 25,000) and `color_scheme`, a path relative to the profiles file. The color importer accepts a JSON or YAML scheme with `foreground`, `background`, 16 `colors`, and an optional `cursor`, using `#RRGGBB` values.

Choose **Settings > Terminal theme** to switch between Dracula Default, GitHub Dark, Gruvbox Light, Miasma Default, and Tomorrow Default. Dracula Default is the default. Relay saves your choice and applies it to the window bars and open panes that use the default palette. A profile's `color_scheme` takes precedence for its terminal text and background. In a GNU/Linux shell, run `ls -l --color=auto` to see file-type colors and permission strings. Terminal programs supply their own color codes.

Choose **Settings > Terminal font** to change the font in all open terminal panes. Relay remembers the selection and adjusts the grid to the chosen font. It bundles the regular faces of Cascadia Mono 2407.24, JetBrains Mono 2.304, Hack 3.003, and Iosevka Fixed 34.9.2. Cascadia Mono is the default. The bundled fonts and their copyright notices are covered by [LICENSE-FONTS](LICENSE-FONTS).

Choose **Settings > Terminal font size**, or press **Ctrl+=** to grow the text and **Ctrl+-** to shrink it while a terminal has focus. **Ctrl+0** resets the font size to 14 px. Relay saves the size and applies it to all open panes.

In the SFTP browser, blue icons mark folders, purple marks symbolic links, and green marks executable files. Symbolic permissions such as `rwxr-xr-x` appear next to each entry when the server supplies them. Amber highlights group or other write access and set-ID permissions.

Open **Connections > Add connection > SSH login** to save a host, port, username, and verification settings. **Edit login** updates saved connection settings. **Remove login** removes the managed profile and its saved credential after confirmation. Managed logins are stored in `%LOCALAPPDATA%/Relay/ssh-logins.toml`. Relay migrates existing logins and trusted host keys on startup. Previously saved passwords remain available through Windows Credential Manager. Profiles loaded with `--profiles` remain separate.

For a standard SSH login, enter a connection name, host, and username. Leave port 22 unless the server uses a different port. Enter a password to store it in Windows Credential Manager, or leave it blank to be prompted when connecting. Under **Advanced settings**, enter a verified fingerprint or known_hosts path if available. Leaving the verification field blank uses Trust on First Use. For password followed by keyboard-interactive, enable both **Keyboard-interactive** and **Send a password first** under Advanced settings.

For a password-based jump server, open **Advanced settings** and enter the jump host IP or hostname. The jump username defaults to the destination username and the jump port defaults to 22. Enter a jump password to save it separately in Windows Credential Manager, or leave it blank to use an existing saved password or be prompted. Use either this inline jump host or saved jump profile IDs.

**Connections > Add connection > EC2 SSH login** creates a native key-pair profile. Ubuntu is the default. **Ubuntu**, **Amazon Linux**, and **Debian** select `ubuntu`, `ec2-user`, and `admin` respectively. Enter a reachable DNS name or IP and select the private key. The optional passphrase is stored in Windows Credential Manager. **Advanced** lets you select an existing SSH jump profile or use an OpenSSH known_hosts file. The default, **Trust on First Use**, records the first host key for each host and port in the per-user trust store and rejects changes.

Existing profiles configured with `ec2_instance_connect` continue to use native IAM authentication. The key-pair form creates ordinary SSH profiles.

Choose a saved EC2 profile from the terminal menu beside **+** to enter its current IP address or hostname before connecting. Leave the address blank to use the saved one. A new address for a saved connection is written to its profile when you click **Connect**. Addresses entered for connections loaded through `--profiles` apply only to that session. Relay still uses the profile's SSH host-key verification settings.

For a live check on an authorized instance, set `RELAY_EC2_INSTANCE_ID`, `RELAY_EC2_REGION`, `RELAY_EC2_HOST`, `RELAY_EC2_USER`, and either `RELAY_EC2_HOST_FINGERPRINT` or `RELAY_EC2_KNOWN_HOSTS`. Optionally set `RELAY_EC2_AWS_PROFILE` and `RELAY_EC2_AVAILABILITY_ZONE`. Run:

```powershell
cargo test --locked -p relay-terminal-core --features ssh live_ec2_instance_connect -- --ignored
```

**Connections > Add connection > Import OpenSSH config** imports concrete `Host` aliases, including wildcard defaults, top-level `Include`, `HostName`, `User`, `Port`, one `IdentityFile`, and a single `UserKnownHostsFile`. `ProxyJump` accepts comma-separated aliases and `user@host:port` entries, including bracketed IPv6. Nested jump chains are resolved in order. Each hop still verifies its own host key. Existing managed profiles are preserved.

OpenSSH import evaluates `Match all`, `host`, `originalhost`, `user`, `localuser`, and `final`, with negation and comma-separated patterns. Criteria such as `exec` and `localnetwork` and conditional `Include` require manual translation. Imported `ProxyCommand` supports quoted arguments and `%h`, `%p`, `%r`, `%n`, and `%%`. Relay preserves shell expressions and asks before saving them. On connection it runs them with `cmd.exe` on Windows or `/bin/sh` on Unix. Shell syntax must suit the platform.

SSH runs in process using `russh`. Configure a verified `host_key_sha256` fingerprint or point `known_hosts` at an existing OpenSSH file. Paths are relative to the profiles file unless absolute. Imported files are read at connection time. Matching supports hashed hosts, pattern lists, and `[hostname]:port` entries. Unknown, changed, and revoked keys are rejected before authentication. OpenSSH `@cert-authority` entries enable host certificate negotiation. The certificate must be signed by the configured CA, be currently valid, name the destination in its principals, and contain no unsupported critical options.

Choose `identity_file`, `password_prompt = true`, `password_env`, `agent = true`, or `keyboard_interactive = true`. For encrypted identity files, set `passphrase_env` to the name of an environment variable. On Windows, agent authentication uses the OpenSSH agent pipe by default and accepts a named pipe in `SSH_AUTH_SOCK`. Load your key with `ssh-add` before opening the tab, or set `agent = true` and `pageant = true` to use Pageant. Keyboard-interactive can follow another method, such as an agent key followed by a one-time code. Relay displays the server's challenges in the tab and masks fields marked as secret.

```toml
[[profiles]]
id = "ssh-agent"
name = "SSH with agent and MFA"
[profiles.transport]
type = "ssh"
host = "server.example"
user = "dev"
known_hosts = 'C:\Users\YourName\.ssh\known_hosts'
agent = true
keyboard_interactive = true
socks_ports = [1080]
```

Local forwards and SOCKS5 listeners bind to client IPv4 loopback. Reverse forwards request a server loopback listener and connect to the specified client loopback destination port. SOCKS5 supports unauthenticated TCP CONNECT for IPv4, IPv6, and DNS names. The server resolves DNS names, for example when a client uses `socks5h://127.0.0.1:1080`. UDP and SOCKS BIND are unsupported. The forward listeners close with the SSH connection.

### SSH routes and session options

Add these settings under a destination's `[profiles.transport]` in `profiles.toml`. Each ID in `jump_hosts` must refer to an SSH profile with its own username, credentials, and host verification. List the hops in order from the client toward the destination. Put the outbound proxy on the destination profile. It tunnels to the first jump host, or to the destination for a direct connection. **Edit login** also accepts jump profile IDs and proxy URLs.

```toml
jump_hosts = ["bastion", "inner-bastion"]
outbound_proxy = { kind = "http_connect", host = "proxy.example", port = 8080 }
reuse_session = true
agent_forward = false
```

Use `kind = "socks5"` for SOCKS5. Both proxies resolve destination names. To enable HTTP Basic or SOCKS5 username/password authentication, set both `username` and `password_env` on `outbound_proxy`. The password is read from the specified environment variable and is sent to the configured proxy over its TCP connection.

```toml
outbound_proxy = { kind = "socks5", host = "proxy.example", port = 1080, username = "dev", password_env = "RELAY_PROXY_PASSWORD" }
```

For a local ProxyCommand helper, use `proxy_command` instead of `outbound_proxy`. Configure an absolute path to a trusted executable and its arguments in the profile file. On Windows, use an `.exe`. Relay invokes the executable directly and uses its stdin and stdout for the SSH tunnel. Each argument expands `%h` to the host, `%p` to the port, `%r` to the username, and `%%` to a literal percent sign. With jump hosts configured, those placeholders describe the first jump.

```toml
proxy_command = { program = 'C:\Tools\nc.exe', args = ["%h", "%p"] }
```

 `reuse_session` shares an active SSH transport among sessions with identical profile and route settings. Shells retain separate PTYs.

Set `agent_forward = true` only for servers you trust to request signatures from your local agent. The forwarding channel permits identity listing, signing, and the OpenSSH session-binding extension. Pageant can be selected with `pageant = true` when agent authentication is configured.

For X11, run a local X server that accepts TCP on loopback and configure its MIT cookie with an environment variable. Relay gives the remote side a fresh cookie and substitutes the local cookie after validating the forwarded X11 setup.

```toml
x11 = { port = 6000, screen = 0, cookie_env = "RELAY_X11_COOKIE" }
login_script = [
  { expect = "ready>", send = "pwd" },
  { expect = "workspace [0-9]+>", regex = true, send = "ls" },
]
```

The X11 environment variable takes 32 hexadecimal digits. Login scripts run per shell, have a 60-second matching window, and send a newline after each step. An empty `expect` sends immediately. Scripts are profile data. Keep passwords and passphrases in the credential store.

Click the floating folder icon in a connected SSH pane to browse with breadcrumbs, edit the remote path, or filter by filename. Hover over a row for actions and file metadata, or right-click to open its context menu. Drag the left edge of the drawer to resize it. Upload multiple files or folders using the picker or drop them into the panel once the remote folder is ready. On Windows you can also copy the items in Explorer and click **Upload copied files**. Download a file or an entire folder, create folders, rename entries, and confirm before deleting files or directory trees. Transfers preserve existing destination files. A failed batch can leave newly created files or folders. Folder download skips symbolic links and special files. Folder upload rejects symbolic links and Windows reparse points.

When the remote shell emits OSC 7 directory reports, SFTP follows its working directory. Click **Following shell** to pause sync while browsing elsewhere and **Follow shell** to resume. While copying, the panel shows the current path, bytes copied and file size when known, average speed, completed file count, and total bytes copied.

Right-click an entry for download, rename, delete, and **Copy remote path**. Trusted Rust extensions compiled into the desktop app can register an entry-specific provider during app initialization with `sftp_menu::register_sftp_menu_hook`. The provider receives the directory, path, name, and entry type and returns `SftpMenuAction` items. Existing JavaScript plugins need a Rust port.

On Windows, drag the name of a remote file or folder toward File Explorer. Relay downloads it to a temporary location first. Keep holding the mouse button until Windows starts the drag. If you release during the transfer, drag the same row again once Relay says the download is ready. To batch items, right-click each one and choose **Prepare for Explorer drag**, then drag the **Drag prepared items to Explorer** handle. **Copy** also lets you paste the prepared items into Explorer. **Clear** removes the staged copies.

The opt-in Windows GUI smoke test opens the native SFTP panel, submits a Windows Shell data object through the app's OLE drop target, and checks the uploaded bytes on a loopback SFTP server.

```powershell
cargo test --locked -p relay windows_sftp_drop_reaches_loopback_server -- --ignored
```

To run the same test with a real Explorer drag, set `$env:RELAY_SFTP_EXPLORER_DROP = '1'` before running the command. Open the printed fixture path in File Explorer and drag `drop.txt` and `drop folder` into **Relay SFTP Explorer Drop Test**. The test reports each remote path separately and checks the top-level and nested files byte-for-byte against the local fixture server.

Folder deletion plans the tree before removing entries, skips symbolic-link traversal, and removes directories after their contents. It is limited to 4,096 entries and 64 levels per operation. If the server disconnects or rejects part of the deletion, entries already removed stay deleted.

When a session exits or fails to start, **Reconnect** starts a new session in that tab using its original profile. Reconnecting an SSH tab closes its previous connection and forwards.

The Rust Telnet client handles terminal-type and window-size negotiation. The serial transport currently opens a configured port in raw 8N1 mode.

### Remaining desktop parity

| Application area | Native work remaining |
| --- | --- |
| Workspace | Automatic layout recovery, restoring live terminal state, window persistence, tab context menus and command palette |
| Settings and themes | Full preference and profile editor, application theme mapping, keybinding management, and legacy config import |
| Terminal | Full IME, selection and search parity, accessibility and mouse handling, links, file-transfer escape protocols, and fullscreen compatibility |
| Remote and serial | Additional OpenSSH Match criteria, proxy authentication schemes, serial device discovery and line settings, and broader interoperability testing |
| Platform integration | Global hotkeys, tray, shell registration, startup integration, distribution, signing and updates |
| Extensions | Plugin host, permission model, plugin manager, community catalog and built-in plugin migrations |

`TerminalElement` takes a visible snapshot during prepaint and groups adjacent background fills and same-style ASCII text spans. GPUI shapes text using its platform text system. Wide glyphs and combining marks start at their grid column, with fallback selection delegated to the text system. The renderer supports block, beam, and underline cursors. Search is case-insensitive and line-based. Cross-line search, persistent selection while output moves, IME composition, complete grapheme and ligature fidelity, mouse reporting, and clipboard compatibility across full-screen apps need parity tests.

## Concurrency and measurement

The blocking PTY reader and writer have separate threads. The reader parses into the Rust grid and posts to a capacity-one async channel. The GPUI entity wakes through `cx.spawn` and coalesces subsequent wakeups over roughly one 120 Hz frame interval. Prepaint uses a nonblocking grid lock and can reuse the last snapshot. Shaping and paint happen after that lock is released. Resize and history search execute on the background executor. This is a bounded-wakeup design; a Windows presentation trace is needed to determine frame pacing.

```powershell
cargo tree --locked --target x86_64-pc-windows-msvc -p relay -i gpui-pre
cargo run --release --locked -p relay-terminal-core --example burst
```

The pure Rust burst fixture emits 250,000 colored log lines under ConPTY and stops when the VT snapshot includes the final marker. It checks that the scrollback ring holds 25,000 rows. It measures core drain time, bytes, reads, and parser time. For comparisons between native builds, keep the workload, terminal geometry, machine, refresh rate, and build profile fixed.

A historical Windows release run reached the final marker in 5.94 s and retained 25,000 rows. The reader spent 5.09 s inside pipe reads, including time waiting for the producer, 795 ms parsing, and 7.7 ms waiting for the grid lock. This run used the Rust producer without key probes. It points toward tracing producer writes and ConPTY delivery before changing the grid lock or LTO settings.

## Historical delivery milestones

| Milestone | Work | Acceptance |
| --- | --- | --- |
| 1. Native shell | Build and smoke-test a Win32 window, local ConPTY shell, DockArea splits, resize, copy/paste, and search. Add physical keyboard and rendering traces for typing during a burst. | Local shell commands run in either pane. Final marker arrives and scrollback stays at 25,000 rows. p95 key-to-scheduled-paint stays below 16 ms during the burst. |
| 1a. Throughput and footprint | Instrument blocked PTY reads, parser time, snapshot contention, and GPUI submission separately. Compare the current lock with a background snapshot publisher and thin LTO with LTO disabled, changing one variable per run. | Match or beat the prior 2.69 s interactive xterm drain on the same workload and machine. Target p95 below 8.33 ms on a verified 120 Hz display. Target under 45 MB idle private working set after one shell settles and under 150 ms from cold process launch to the first usable prompt. Report individual runs and the median. |
| 2. Workspace | Add commands for new tabs and arbitrary splits, layout persistence, profile drawer, terminal color scheme import into `Theme`, and validated TOML/YAML hot reload. | Tab order, split geometry, profile and theme choices survive restart. Invalid edits retain the last valid config. Re-run latency, startup, and memory tests with multiple panes. |
| 3. Remote and extensions | Extend the SSH, SFTP, Telnet, and serial implementations with the remaining authentication, file management, and device settings. Add a documented Lua or Wasm extension interface. | Test connect, resize, disconnect, and reconnect with a local fixture for each transport. Verify per-session cleanup, explicit plugin permissions, and bounded background work. |

For the latency gate, timestamp real injected key events, correlate the echo in the VT grid with the submitted GPUI frame, and use Windows presentation timing to verify when that frame reaches the display. Keep the key-to-frame and key-to-display metrics separate. For startup and memory, measure a release executable with one default shell and record the machine, Windows version, and shell profile.

## Session transcripts

Relay records terminal output automatically. Open **Settings > Open session logs** to find UTF-8 text files grouped by profile, named with the profile name, the creation date and time in UTC, and a session number. Logs are stored under %LOCALAPPDATA%\Relay\session-logs. Each tab, split, and reconnect gets its own file. **Record new sessions** controls future sessions.

The transcript includes commands the shell echoes and the output it sends to the terminal. Relay skips terminal control sequences and leaves hidden input such as passwords out of the file. Any sensitive text printed on screen can appear in the transcript. The files stay on the local machine and are kept until you remove them.
