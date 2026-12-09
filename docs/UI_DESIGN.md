# UI design

The client is a desktop workspace, not a website: one window with a left panel, session tabs and a work area. It is light, restrained and quiet, so the terminals are what moves. This document records the visual system; the tokens live in `apps/web/src/app.css`.

## Scene

One developer at a desk in daylight, often for hours, switching between a few rooms and their agent terminals. The interface has to be calm to look at for a long time and readable at a glance between keystrokes. The client is light for that reason; the terminals stay dark.

## Layout

```text
┌───────────────┬──────────────────────────────────────────────┐
│ Atreon        │ [Codex ×] [App.tsx ×] [⑂ diff ×]   ⚙ ▥ ▤ ☀ Stop│  session bar
│ prod · 0.1.0  ├──────────────────────────────────────────────┤
│               │                                              │
│ Overview      │  Overview, a session, Repositories, Files,   │
│ Repositories  │  Agents or Integrations                      │
│ Files         │                                              │
│ Agents        │                                              │
│ Integrations  │                                              │
│───────────────│                                              │
│ Rooms     ≡ + │                                              │
│ [Find  Ctrl K]│                                              │
│ ● Title    #7 │                                              │
│   feat/x   ⇅12│                                              │
│   ◆ Working   │                                              │
│ ● Title    #6 │                                              │
│ › Closed    3 │                                              │
│───────────────│                                              │
│ Disconnect    │                                              │
└───────────────┴──────────────────────────────────────────────┘
```

- **Left panel.** It shows the instance (a mark in the accent for `prod`, amber for any other instance, then name and version) and the five places: Overview, Repositories, Files, Agents and Integrations. Below them is every room, with the open ones first and the closed ones folded away. A room row shows the state, the title and `#ID`, then the branch and, when there is one, the newest pull request of that branch with GitHub's symbol and colour for its state (open, draft, merged, closed); the number links to it. Under it is the room's live agent session (the console is always beside it, so it is not listed), with its logo and what it appears to be doing: *Working* (writing to its terminal now), *Review* in amber (it worked after your last input, went quiet, and you have not opened or touched its session since) or *Open*. Opening the session, or moving the pointer, clicking, scrolling or typing in it, clears *Review*; a session left open on screen while you are away stays amber. *Review* covers both a finished turn and an agent stopped on a question or an approval: from terminal timing alone the two look the same. A session waiting for review also shows an amber dot on its tab, and the browser tab's title starts with how many are waiting, for example `(2) Atreon · dev`. The list button in the Rooms header hides the sessions; a hidden room keeps a small activity dot. A room row opens the room's running agent session; a room with no agent running opens the room window, where a conversation is resumed or started. A session row opens its session. The settings button on a room row (shown on hover and on the room in view) opens the room window.
- **Rooms have no address.** New rooms and existing ones open in windows (modals) over the current view: *New room*, and the compact room window. The shell is not offered as an agent and console runs are not listed: a console is always available beside the agent. Its header carries the state, title, number, kind and branches; its tabs are Overview (start an agent, the three most recent conversations, worktrees), Findings, Azure (the linked work item and its descendants, see [integrations](INTEGRATIONS.md)) and Handoff. Lifecycle actions sit in the window's footer. A room closes only while no agent or console of it runs; until then *Close room* is disabled and the footer asks to stop its session (closing a session tab does not stop it; the session bar's Stop does). *New room* creates a new branch, named after the type and name, or continues an *Existing branch*: then only the repositories are chosen, with no base ref, and the branch field fetches them and suggests their local and `origin` branches as the operator types (a dropdown filtered by the text; arrow keys and Enter pick one). Branches checked out elsewhere are shown but cannot be picked, and a branch missing from one of the chosen repositories is flagged. A name that is not listed is still accepted as typed. Starting or resuming an agent closes the window and opens the session. A session tab whose run was cut off by a server restart resumes the conversation by itself in the same tab; a run that ended otherwise shows *Resume* in the session bar (see [run states](SESSION_DESIGN.md)).
- **Room tabs.** A session has one bar: the room's tabs on the left and the session's buttons on the right (room settings, explorer, console, terminal colours, Stop), with the run's state only once it has ended. The room's title is in the left panel, so tabs name the agent (*Claude Code*, *Codex*, *OpenCode*) or *Console*; the tooltip adds the room and whether the run continues an earlier conversation. A room keeps at most one agent tab and one console tab: opening another session of the room replaces the tab of the same kind (the replaced run keeps going). It also keeps one review tab: opening another file from *Changes* replaces it in place, asking first when it has unsaved edits. Explorer file tabs are not limited. Tabs are remembered in this browser; other rooms' tabs come back when their room is shown from the left panel. Closing a session tab never stops the run; closing a file tab with unsaved edits asks first. The shown tab closes with Cmd+W on macOS or Ctrl+Shift+W on Linux and Windows (the terminals' keys, so Ctrl+W still reaches the shell), or Alt+W (Option+W) anywhere. A browser keeps Cmd+W and Ctrl+Shift+W for its own tabs and windows and the page cannot take them, and on macOS the desktop app's standard menu closes the window with Cmd+W, so there Alt+W (Option+W) is the one that works.
- **Copying from a terminal.** Cmd+C on macOS (Ctrl+C or Ctrl+Shift+C elsewhere) copies the selection to this computer's clipboard; without a selection Ctrl+C still interrupts. In agents that use the mouse (OpenCode), Option-drag on macOS (Shift-drag elsewhere) selects text. Text an agent copies itself (OSC 52: Claude Code's `/copy`, OpenCode's selection) goes to this computer's clipboard; Safari and the desktop app allow that only during a click or key press, so when the browser refuses, a *Copy to clipboard* button appears. An agent can never read the clipboard.
- **Ports.** The bottom of the left panel lists the TCP ports the room in view listens on, refreshed every 5 s while open (it folds away). The agent's own ports (the agent and helpers it starts without a shell, such as Codex's app server) are left out. A warning mark means the port is open to the network (it listens on `0.0.0.0`, `::` or another non-loopback address), so it is reachable without the tunnel. In the desktop app, *Forward* opens the port on this computer and shows a `localhost:<port>` link; in a browser, *Copy ssh* copies the command. See [desktop app](DESKTOP_APP.md#port-forwarding).
- **Changes.** The right panel's second view lists each worktree's Git changes, refreshed every 5 s: the branch with commits ahead of and behind the base, a merge, rebase, cherry-pick or revert in progress, then *Conflicts*, *Uncommitted* (worktree and index against `HEAD`) and, folded, *Branch vs base* (`HEAD` against the merge base, as a pull request shows it). Each row has a status letter, the line counts and, on hover, Accept and Reject. A click opens a review tab: the earlier version beside the current file (*Split*, with an arrow per change to put the earlier text back) or *Inline* (Accept and Reject per change); the current file can be edited and saved. A file with conflicts shows each block with *Accept current*, *Accept incoming* and *Accept both*; *Mark resolved* is refused while markers remain. File actions: *Accept* stages the file (`git add`), *Undo accept* unstages it, *Reject* puts back the version from `HEAD` (uncommitted) or the merge base (branch, worktree only) after asking, and keeps a copy of the current file in `.atreon/discarded/`. Nothing is committed: commits stay with the agent or the operator. Only files Git lists can be read or acted on; the server turns off `core.fsmonitor`, external diff and text conversion and uses literal paths, because the repository is data.
- **Room explorer.** In a session, a panel on the right (shown or hidden with the panel button in the session bar, resizable from its left edge, remembered in this browser) shows the room folder as a tree: its worktrees and `.atreon/`, with the same rules as the Files view. A click on a file opens it in a tab of the room, in place of the agent's terminal, which stays connected underneath; the console stays below. A file tab edits text files with the same editor and checks as the Files view (save with Ctrl+S; a file changed on disk since it was opened asks for a reload). Unsaved edits survive switching tabs until the page is reloaded. At the bottom of the panel, a foldable *Ask the agent* sheet lists the requests the hub teaches every agent (update the room plan, leave the next steps before stopping, record a finding, read the linked Azure work item) with the command each runs; a click copies the request to paste into the agent, and the fold is remembered in this browser. Uploads, downloads, search and the Markdown preview stay in the Files view, which the explorer's *Open in Files* button opens at the room. The address of the work area is `#/`, `#/runs/<id>`, `#/repositories`, `#/files`, `#/agents` or `#/integrations`; an old `#/rooms/<id>` link opens that room's window.
- **Room docs.** When the instance has the [room docs site](ROOM_DOCS.md) turned on, the left panel ends its places with a *Room docs* link that opens the site in a new tab. The site has its own design (a reading surface), described there.
- **Integrations.** One panel per service. Azure DevOps takes the organization, project and a token in a password field; a saved token is never shown again.
- **Overview.** It is shown when no session is in view: what is running now, the rooms active most recently, and whether agents and repositories are ready.

## Files

```text
┌─────────────────────────────────────────┬┬──────────────────────────────────────┐
│ ← ⌂ [/srv/atreon/rooms/fix-login/frontend] ☰ ▦ ↓ ⟳ ││ ▤ …/fix-login/frontend/src/app.ts ● Save │
├─────────────────────────────────────────┤├──────────────────────────────────────┤
│  ▭        ▭        ▤                    ││  1  import { … }                     │
│  src      docs     README.md            ││  2                                   │
├─────────────────────────────────────────┤│                                      │
│ ⌕ Search in frontend                    ││                                      │
│ 3 items                                 ││                                      │
└─────────────────────────────────────────┴┴──────────────────────────────────────┘
```

A Finder-like explorer for reading and editing files without a terminal. It starts at *Home*, the instance's managed root, which shows `rooms/` and shortcuts to the agents' configuration (Claude Code, Codex, OpenCode); `data/` and `repositories/` are never shown. `rooms/` lists the rooms, newest first, by number and title; a room lists its worktrees and its `.atreon/` folder. The explorer shows the real folders, so a path copied from a terminal can be pasted in the address bar and opened with Enter; a path outside these areas is refused with a message, and the current folder stays on screen. *Back* (also Alt+Left) goes to the folder that contains the current one, while that is still in the explorer, and *Home* returns to the managed root. Folders open with a double-click or Enter; a single click on a file opens it in the editor.

Two views: *List* (the default), with names and sizes, and *Icons*, a grid of medium icons (32 px) with names below. The view and the width of the folder pane are remembered in the browser. The line between the folder and the editor can be dragged left and right (text is not selected while dragging), or moved with the arrow keys when focused. The status bar shows the number of items and *Read-only* where files cannot be edited. Files show a code, text or plain page symbol; a shortcut or symbolic link has a small link mark.

Files move between the server and the operator's computer. Dropping files or folders from the computer on the folder pane (not the editor) uploads them to the open folder when it can be edited; while dragging, an overlay names the folder, or says why it cannot take files (read-only areas and listings). The upload shows the file being sent and the overall progress with a bar, keeping the dropped folders' structure, one file after another, up to 512 MiB per file; if some already exist the operator is asked once whether to replace them or keep them. *Download* saves the selected file or folder, or the open folder when nothing is selected; a folder (or a whole room) comes as a ZIP archive. The browser saves the download as it arrives.

The search field at the bottom looks for names, as you type, in the open folder and everything below it; results show where they are, and open like any entry. In Home and the rooms list it filters what is shown.

The editor on the right is CodeMirror 6 in the app's light colours, with highlighting for JavaScript, TypeScript, Rust, HTML (also used for Svelte and Vue), CSS, JSON, Markdown, Python, YAML and TOML, loaded on first use. The header shows the file's full path, a dot while there are unsaved changes, a *Read-only* badge where editing is not allowed, *Preview* for Markdown and *Save* (also Ctrl+S or Cmd+S). Opening another file, reloading or closing the browser tab with unsaved changes asks first; the open file and its unsaved text survive a visit to another place. If the file changed on disk since it was opened, saving is refused and a notice offers *Reload*.

The Markdown preview is rendered with raw HTML disabled, so HTML in a file is shown as text and never runs; links open in a new tab, and images show as their alternative text instead of being fetched. HTML files are shown as source only. The room window's worktree rows have an *Open in Files* button.

## Tokens

| Role | Token | Use |
|---|---|---|
| Canvas | `--canvas` | Work area |
| Chrome | `--chrome` | Left panel, session bar, sign-in background |
| Surface | `--surface` | Panels, windows, controls |
| Lines | `--line`, `--line-strong` | Separators; control borders |
| Ink | `--ink`, `--ink-2`, `--ink-3` | Primary, secondary and tertiary text (tertiary meets 4.5:1 on white) |
| Accent | `--accent`, `--accent-soft`, `--accent-line` | Primary actions, selection, live state, focus. Never decoration. |
| States | `--ok`, `--warn`, `--danger` and their `-soft` grounds | Signed in or ready; untested or needs attention; failed or destructive |

Colours are OKLCH: stone neutrals with a slight warm tint and a single patina-teal accent. The type is the platform's own UI font (San Francisco, Segoe UI, Ubuntu or Cantarell) at 13 px, on a fixed scale of 11, 12, 13, 14, 16 and 20 px. Monospace is used only for paths, branches, refs and versions. Radii are 6 px for controls, 8 px for rows and 12 px for panels. Shadows appear only on raised controls and overlays.

## Components

- **State.** A dot and a short sentence-case label (`StateBadge`), or the dot alone with the label as its tooltip. Live states (running, setting up, cloning) use the accent dot and breathe slowly; that motion is the only one that repeats. Failed is red, attention amber, and ready, succeeded or signed in green.
- **Conversations.** A conversation shows its agent's logo, the title the agent gave it (see [conversation titles](AGENT_ADAPTERS.md#conversation-titles)), when it was last used and *Resume*. Runs, anchor and scope move to the tooltip.
- **Symbols over tags.** A signed-in agent shows a check, an untested version a small warning sign with its explanation as the tooltip, and a continued conversation the resume symbol. Words appear only where action is needed ("Not signed in"). Icons come from `Icon.svelte`: one authored set on a 16 px grid with 1.5 px round strokes. Emoji and text glyphs are never used as icons.
- **Session bar.** It shows the agent's logo, the room title (which opens the room window), the state and, when it applies, the continued-conversation symbol. On the right are icon buttons for room details, the console and the terminal colours, then Stop. Stop ends the session as a whole, the room's agent and its console together, after one confirmation; it shows while either still runs. The console opens by itself only beside a running agent; beside an ended session the pane offers *Open console*, so looking at an old session never starts a shell that keeps the room from closing. The first sessions show a short hint pointing at the colour switch, until it is used or dismissed. OpenCode sessions have no colour switch.
- **Terminal.** Terminals are dark by default, because agent TUIs pick their colours for a dark background. Claude Code, Codex and the console can be switched to a light terminal, with an ANSI palette dark enough to read on it; the choice is kept per browser. OpenCode is always dark: its full-screen theme does not work on a light terminal. Pasting an image (from any screenshot tool) saves it in the room's `.atreon/uploads/screenshots/` on the server and pastes that path instead, because the agents read the server's clipboard and files, not this computer's. Files dropped on the terminal, or copied and pasted, go to `.atreon/uploads/files/` with their names, and their paths are pasted, separated by spaces; folders are not sent. A message shows while they are sent. Text pastes are unchanged. Being in control shows nothing. Watching, reconnecting and ended show a small notice in the corner, with *Take control* when it applies.
- **Windows.** Windows are centred, 14 px radius, with a soft deep shadow and a 200 ms ease-out entrance. Escape closes them while nothing is running.

## Rules

- Use the platform's standard controls: buttons, inputs, selects, tabs and tables. Keep one button vocabulary: primary (accent), default, ghost, icon and danger.
- Motion lasts 120 to 250 ms and only conveys state. Reduced motion is respected.
- No hero numbers, eyebrow labels, gradient text, glass effects, side-stripe borders or nested cards.
- Splitters (the explorer's left edge, the agent and console divider, the Files split) follow the pointer once per frame, never select text or let a terminal or editor take the pointer while dragged, and can be moved with the arrow keys when focused. The room explorer takes at most half of the session area, and each row of its *Ask the agent* sheet reads "Topic – command" over the short request it copies, wrapping instead of clipping when the panel is narrow.
- Inside a window, panels sit flat: the findings and handoff panels lose their card border there.
- Ask for confirmation with the page's own dialog (`ask()` in `lib/confirm.svelte.ts`), never `window.confirm`, `alert` or `prompt`: the desktop app's webview (wry 0.58 on macOS) does not implement them, so `confirm` returns false at once without showing anything.

## Limitations

- Session activity is judged from terminal timing only (see `GET /activity`): output within 0.4 s of a keystroke or resize counts as an echo, output in the last 3 s as working, and output before the first keystroke (the welcome screen) never needs review. An agent that redraws a spinner while waiting, or prints nothing while thinking, can be shown wrongly. The server never reads the output for this.
- Pull requests are read with `gh pr list` as the service user, once a minute. Without `gh`, or for repositories without a GitHub remote, none are shown; a signed-out `gh` shows a note in the left panel.

- The file explorer cannot delete or rename files or create empty folders (empty folders in an upload are skipped), uploads files one at a time up to 512 MiB each, downloads folders as uncompressed ZIP archives up to 60,000 entries and 3.5 GiB, searches by name only (not content), opens text files up to 2 MiB only, and treats any file that is not UTF-8 (or has a NUL byte near its start) as binary. `.git` is hidden, room `.atreon/` folders are read-only, and in the agents' configuration only the files listed in [the file explorer boundaries](ARCHITECTURE.md#file-explorer-boundaries) are shown, without credential-like names. Symlinks that lead out of their folder are not listed. Folders that are not part of a room or of the agents' configuration (such as a future instance-wide folder) cannot be opened yet. Saving replaces the file (a new inode), which breaks hard links.
- A pasted image or dropped file reaches an agent as a file path (at most 20 MiB each). Claude Code, Codex and OpenCode attach an image when a pasted text is the path of an image file; if a version does not, the path stays in the prompt and the agent can still open the file. Uploads are not cleaned up; they stay in the room until it is deleted. Only the clipboard's image is sent: a clipboard holding only a file's name or path, without the image, pastes that text.
- There is no dark theme for the interface yet; only the terminals are dark.
- On a light terminal some agent colours can be hard to read; switch back to dark or set the agent's own theme (for example `/theme` in Claude Code). OpenCode cannot use a light terminal.
- The design has not been verified with automated screenshots: the development host has no browser.

## UI updates

An upgrade must never require clearing a cache by hand. Three parts make sure of it:

- The server sends the UI with `Cache-Control: no-cache`, so a browser or the desktop app revalidates it on every load (a short 304 response when nothing changed).
- Each UI build has its own ID, compiled into the page and written to `version.json`. An open page reads `version.json` every minute and whenever it comes back into view. When the ID differs, the server was upgraded: the page reloads itself at a quiet moment, when it comes back into view or after 30 s without keyboard, pointer or wheel input, so typing in a terminal or a form is not cut off. Terminals reconnect and runs keep going on the server. When something unsaved would be lost (a file edit, an open *New room* form), it shows a notice with a *Reload* button instead and waits.
- The desktop app opens the instance with a new `?launch=` query on every connect, so even a page cached before these rules existed is fetched again.

A desktop app built before this change keeps its old cache until it is rebuilt once, or until its cache is cleared.
