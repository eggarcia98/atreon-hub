# Concepts

## Instance

An instance is one installed copy of Atreon Hub. Each instance has its own configuration, data folder, port, token and systemd service. You can run several on one server, for example `prod` for real work and `dev` for testing, and they never share data. See [Administration](administration.md).

## Repository

A repository is a Git clone the hub manages. You clone it from the Repositories page. The hub fetches on request. You can [edit its local name and base branch](getting-started.md#edit-a-connected-repository) or sync a renamed GitHub origin. The base checkout stays on its current commit. Rooms work in worktrees made from it.

## Room

A room is one piece of work: a feature, a bug fix, a task or a hotfix. It holds one or more repositories, and each one gets a **worktree** (an extra working folder of the same Git repository) on the room's branch:

```text
rooms/
  fix-login/                # the room folder
    frontend/               # worktree on feat/fix-login
    backend/                # worktree on feat/fix-login
    .atreon/                # the room's plan, findings and logs
```

The branch is named after the type and title (`feat/fix-login`), or you can continue a branch that already exists. A branch can be checked out in only one worktree at a time.

A room moves through these states:

| State | Meaning |
|---|---|
| Ready | Its worktrees exist; agents can run. |
| Closed | No new sessions. Everything is kept and it can be reopened. |
| Released | Its worktrees were removed. Branches, plan and findings remain. |

**Release** removes a room's worktrees, but only after these checks pass:

- nothing is running in the room;
- the worktree has no uncommitted or untracked files;
- no merge or rebase is in progress, and the worktree is not locked;
- there are no commits outside a branch.

Before you confirm, it lists the ignored files that will go with it (such as `node_modules/`).

**Delete** goes further: it also removes the room's folder and history. You confirm it by typing the room's ID.

Neither ever force-removes anything or deletes a branch.

## Pre-room

A pre-room is a short conversation with an agent before you open a room. Use it to talk an idea through: whether it is worth doing, the risks and vulnerabilities in the code involved, and how to split related findings into rooms that do not overload one session.

- Each repository gets a worktree **detached at its base commit**, with no branch. Do not commit or push from it.
- It keeps **no plan, no findings and no docs page**. The agent writes a **proposal** instead: a verdict, feedback, and the rooms it suggests, with branch names, repositories and findings.
- When the proposal changes, a pop-up shows it at the top of the web UI. **Create room** opens the new-room window filled from one suggested room. Nothing is created until you confirm.
- **Discard** deletes the pre-room and every change in its worktrees, committed or not, after listing them. It is still refused while a worktree is locked. Running sessions are stopped first, and branches are kept.

Pre-rooms take their IDs from the same sequence as rooms.

## Agents, sessions and runs

- An **agent** is a coding tool: Claude Code, Codex or OpenCode.
- A **session** is one conversation with an agent in a room.
- A **run** is one time that conversation is running. Resuming a session starts a new run of the same conversation.

A room runs one agent at a time, so two agents never edit the same files at once. Next to it, the room has a **console**: a plain shell in the same worktree.

The agent starts in one worktree, its **anchor**. By default it can also use the room's other worktrees. OpenCode is the exception: it sees only its own (see [Agents](agents.md)).

### When the connection drops

- **Your connection drops** (Wi-Fi, sleep, closing the browser): the agent keeps running on the server. Reconnecting shows the same screen.
- **The server restarts** (an upgrade, a reboot): its agents stop, and their runs are marked *interrupted*. An open tab of that session resumes the conversation by itself. Otherwise, use **Resume** in the room window.

Only one window types into a terminal at a time; others watch until they choose **Take control**.

## Plan and handoff

Each room has a **plan**: summary, scope, work items with status, questions, decisions, next steps and a log. Agents read it before they start and keep it current with the `atreon plan` command. It is the room's record of the work, and the [room docs](room-docs.md) site shows it.

A **handoff** is a short message generated from the plan. It lets a new session continue where another left off. You see the exact text before it is sent.

## Findings

A finding records something noticed along the way: a bug, a security concern, a performance issue, a refactor or an improvement. Each has a type, a severity and a status. You add findings from the room window, or ask an agent to add one. They are kept as Markdown files in the room and survive release.

## What the hub never does

- Call a model on its own, or choose agents, retries or cleanups for you.
- Bypass an agent's approval prompts.
- Force-remove a room's worktree, delete a branch, or touch your main checkouts. Discarding a pre-room is the one forced removal, and only after you confirm the listed losses.
- Push, open pull requests or merge.
- Let one instance touch another's data.
