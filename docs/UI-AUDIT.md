# Relay UI audit

## Dependency decision

Keep the existing GPUI Kit integration. Relay pins registry `gpui-kit` 0.13.0 with the `gpui-pre`, `component` and `assets` features. The lockfile resolves `gpui-base` and `gpui-component` 0.13.0 and `gpui-pre` 0.3.16. Startup already uses Kit window setup and the existing asset source. A standalone component dependency would duplicate the boundary the app already uses. Check exact APIs in the pinned sources before changing callers. The upstream skill listing could not be fetched because npm registry DNS resolution failed. The published design and coding guides are available. [Design guide](https://gpui-kit.com/docs/design-guides/) · [Coding guide](https://gpui-kit.com/docs/coding-guides/)

## Current UI

| Area | Existing building blocks | Gaps to verify or address |
| --- | --- | --- |
| Workspace and chrome | `workspace/mod.rs` composes panels. `workspace/chrome.rs` uses Kit TitleBar, Buttons and PopupMenu, with a custom tab strip. | The 30 px bar and 13 px icons use fixed measurements. Active tabs use a focus indicator and a 1,650 ms loop. Review hover, keyboard focus, close affordance and reduced motion as a group. |
| Terminal and panes | `workspace/panes.rs` uses Kit DockArea and retains split, close, focus and restore logic. `terminal/view.rs` owns the status bar, search overlay and optional SFTP pane. The terminal grid is a custom GPUI element. | The status bar uses a fixed 24 px height. Search insets and SFTP pane bounds use separate literals. The scrollbar has fixed 5 px width and 2.5 px radius. Cursor blink is 500 ms. Preserve grid painting and distinguish cursor and chrome motion from parser or refresh timing. |
| Settings and themes | The titlebar settings menu exposes runtime theme and font controls. `themes/mod.rs` updates the global Kit Theme from Relay's ANSI palettes and loads the existing icons. | Chrome colors derive from repeated opacity values and the theme sets a fixed 4 px radius. Preserve the ANSI palettes and switchable themes while distinguishing chrome surfaces, text, focus and semantic status roles. |
| Connections and forms | `connections/` uses Kit Input, Button and PopupMenu with a custom Connections dialog, grouped list and editor. It already has focus handles, list actions and an empty-folder message. | Check form field validation near the field, consistent row padding and button priorities, initial focus, Escape, and focus return. Keep the existing profile types and credentials behavior. |
| Kubernetes sidebar | `kubernetes/dashboard/` owns controls, sidebar, command input and result views. | Audit loading, empty, partial and failed results together, then check sidebar and comparison-column geometry at narrow widths. Preserve log and command behavior. |
| SFTP sidebar | `sftp/browser.rs` already uses a virtualized uniform list, Kit Input, Buttons and context-menu hooks. | Rows use fixed 30 px geometry with allocation shared by layout and virtualization. File-type colors are hardcoded in light/dark pairs. Review semantic status colors, loading and empty feedback without changing IO, transfers or Explorer integration. |
| Dialogs and menus | Standard dropdown menus coexist with a custom Connections overlay and native confirmation prompts. | Verify off-screen placement, dismissal and focus return before replacing any custom overlay. Preserve the existing confirmation semantics. |

## Order

1. Establish shared chrome spacing, radius, typography and state colors on Kit's theme. Preserve terminal-specific ANSI, cursor and selection colors.
2. Reuse the existing TitleBar, DockArea, menus and virtualized list. Apply library components to custom UI only where their interaction contract matches.
3. Polish tab and pane states, keyboard focus and the Connections and SFTP feedback paths. Use current actions, tooltips and saved state as compatibility checks.
4. Add opt-out motion settings before introducing new transitions. Inspect the pinned component APIs for hooks that support reduced motion, then keep animation out of terminal grid rendering.
5. Check contrasting themes, the target Windows scale factors and busy-terminal frame behavior. Run the existing Windows smoke scenarios after the native UI changes.

The audit is a source inventory. Visual contrast, platform backdrops, and accessibility at every requested scale still need desktop verification.
