# Using the workspace

## Layout

The **left panel** has the main pages (Overview, Repositories, Files, Agents, Integrations, Updates) and every room. Open rooms come first and closed ones are folded away. Each room shows:

- a status light for its session (see below);
- its branch and its newest pull request;
- its running agent, marked **Working** while the agent writes, or **Review** (amber) when it finished something you have not looked at yet.

Rooms and pre-rooms use the same colours:

- **Grey:** you stopped its session with **Stop**, no agent has run in it yet, or the room is closed.
- **Red:** the room's setup failed.
- **Blue:** any other state: a session running, one that ended without **Stop**, or a room being set up. Point at the light to see which.

With sessions hidden under rooms, an amber dot on the right marks the ones to review.

If the connection drops, a notch at the top of the window shows **Lost connection to the server. Reconnecting…** and disappears when the connection recovers.

Below the rooms, **Pre-rooms** lists your pre-rooms; its **+** button starts one from a name and the repositories (see [Pre-room](concepts.md#pre-room)). A pre-room with suggested rooms shows how many.

Clicking a room opens its running session. If nothing is running, it opens the room window, where you start or resume a conversation. The gear button always opens the room window.

The gear button at the bottom, beside **Disconnect**, opens **Settings**. These instance settings are shared across browsers and the desktop app. The sound preference is saved separately in the current browser or desktop app.

- **Room docs link:** the target URL of the *Room docs* link (see [Room docs](room-docs.md)).
- **Left panel:** show or hide running sessions under rooms. The list button next to *Rooms* changes the same setting.
- **This instance:** name, ID, version and the Room docs link, read-only.

The **room window** has four tabs:

- **Overview:** start an agent, see recent conversations, and see the worktrees;
- **Findings**;
- **Azure:** linked work items;
- **Handoff.**

Close, release and delete are in its footer.

A pre-room's window has only **Overview** and **Proposal**. The Proposal tab shows the agent's verdict, feedback and suggested rooms, each with **Create room**. Its footer has **Discard pre-room**, which lists what will be deleted first.

When a pre-room's agent records or changes its proposal, a pop-up shows it at the top. Dismissing hides that version in this browser; the next change shows again.

## Session sounds

By default, the hub plays a short sound when a session in any room needs attention, even if you are working in a different room. Click, tap or press a key in the workspace after opening it to allow audio. To mute it, open **Settings → Notifications** and clear **Play a sound when a session needs attention**.

The sound uses terminal bells when available, such as Codex and Claude Code alerts, and the same Review signal displayed in the room list. Review is inferred when terminal output pauses, so some prompts and approvals may be missed or a pause may sound like finished work. The hub also sounds when it sees a running agent exit on its own. Sounds need a connected workspace. Browsers and phones can pause playback or activity checks in the background.

## Sessions

A session shows the agent on top and the room's console below; drag the divider to resize them. The session bar holds:

- the room's tabs;
- room settings and the explorer;
- the console toggle and the light/dark terminal switch;
- **Stop**, which ends the agent and the console.

Closing a tab never stops anything. On a phone, **Agent**, **Console** and **Changes** switch between full-width panes. See [Phone](phone.md#get-around) for terminal keys and control handoff.

Useful keys:

| Action | Keys |
|---|---|
| Insert a newline in the agent prompt | Shift+Enter |
| Move to the start or end of the terminal input line | Cmd+Left / Cmd+Right (macOS), Home / End (Windows and Linux) |
| Copy the selection | Cmd+C (macOS), Ctrl+C or Ctrl+Shift+C (elsewhere) |
| Paste into the terminal | Cmd+V (macOS), Ctrl+V (Windows and Linux) |
| Select text in agents that use the mouse | Option-drag (macOS), Shift-drag (elsewhere) |
| Close the current tab | Alt+W / Option+W (also Cmd+W in the browser on macOS, Ctrl+Shift+W elsewhere) |
| Save a file | Ctrl+S / Cmd+S |

**Copy and paste text.** On a touchscreen, open **Clipboard** to select text from the current terminal view or tap **Paste** to insert clipboard text or a PNG screenshot directly. Only the controlling client can paste. On a computer, select output and use your usual copy shortcut.

**Paste images or files** into a terminal, or drop them on it. They are saved in the room on the server, and their paths are typed for the agent. When an agent copies text, it goes to your clipboard. If the browser blocks that, a *Copy to clipboard* button appears.

**Open links on your computer.** Cmd+click (macOS) or Ctrl+click a link in a terminal to open it in your browser; the desktop app opens it in your default browser. When an agent or a console command opens a link itself (Codex, `gh pr view --web`, anything that uses `BROWSER`), an *Open in browser* button appears at the bottom of the terminal. Only http and https links are offered, and nothing opens without your click. This works for agents and consoles started after the upgrade, not for a program on another machine reached with `ssh`.

## Changes

In rooms with multiple repositories, the right panel shows the repository name above each branch. Each worktree lists these Git changes:

- **Conflicts**;
- **Uncommitted**;
- **Branch vs base**, which shows what a pull request would show.

Open a file to review it side by side or inline. You can accept or reject whole files or single changes, and resolve conflicts block by block. Rejected files are copied to the room's `.atreon/discarded/` first. The hub never commits: commits are yours or the agent's.

## Explorer and Files

The explorer panel shows the room's folder. Files you open there appear as tabs in place of the terminal, which stays connected underneath.

To create something, click a folder in a worktree and choose **New file** or **New folder**. With no folder selected, Explorer uses the first worktree. Enter a name and click **Create**. New files open in an editor tab.

Below the tree and the changes, two tabs:

- **Ask the agent:** ready-made requests; click one to copy it.
- **Scripts:** the main commands of each of the room's repositories, with the logo of the engine each works on, or its name when it has no logo. Click one to copy it. Run it from the repository's folder.

Agents record the scripts (see [What Atreon tells the agent](agents.md#what-atreon-tells-the-agent)), so a new repository has none until an agent starts work in a room.

The **Files** page is a full file browser of the rooms and the agents' configuration folders. In it you can:

- edit text files;
- preview Markdown;
- upload by dropping files on a folder;
- download files, or whole folders as ZIP;
- search by name.

Credentials and the hub's own data are never shown.

## Ports

The bottom of the left panel lists the ports the room's processes listen on, such as a dev server an agent started.

- In the desktop app, **Forward** opens the port on your computer.
- In a desktop browser, **Copy ssh** copies the tunnel command.
- On a phone, the panel lists the listening ports.

A warning mark means the port is open to the network, not only to the server itself.

## Devices

When the [device simulator](device-simulator.md) is on, the right panel has a **Devices** tab that opens a dev server on a simulated phone.

## Browser

When the [room browser](room-browser.md) is on, a **Browser** tab beside the session tabs opens web pages in a desktop browser on the server.

## The UI updates itself

After a server upgrade, the browser and the desktop app load the new UI by themselves. Reloading the UI never stops an agent.

To update the server itself from the UI, use the **Updates** page ([Administration](administration.md#update-from-the-web-ui)).
