# Getting started

This guide installs Atreon Hub on a server, connects to it from your computer, and runs a first agent.

## Requirements

| | |
|---|---|
| Server | Linux with systemd (tested on Ubuntu 24.04), Git 2.36 or newer, `curl` |
| Build tools | Rust (the version in `rust-toolchain.toml`) and [pnpm](https://pnpm.io) 12 |
| Agents | Any of [Claude Code](https://code.claude.com), [Codex CLI](https://developers.openai.com/codex) or [OpenCode](https://opencode.ai). You can also install them later from the Agents page. |
| Your computer | A modern browser and an SSH client (built into Windows 10+, macOS and Linux), or the [desktop app](desktop-app.md) |

## 1. Install the server

On the server, from a checkout of this repository:

```sh
cargo build --release -p atreon
pnpm install --frozen-lockfile && pnpm web:build
sudo target/release/atreon install --instance prod --web-dir apps/web/dist --dry-run   # review the plan
sudo target/release/atreon install --instance prod --web-dir apps/web/dist
```

This installs the `prod` instance as the systemd service `atreon@prod`, listening on `127.0.0.1:7400`. It runs as the user who ran `sudo`. Add `--user <name>` to run it as a dedicated account instead (see [Administration](administration.md#security)).

Check that it runs:

```sh
systemctl status atreon@prod
```

## 2. Connect

Forward the port from your computer:

```sh
ssh -N -L 17400:127.0.0.1:7400 <user>@<server>
```

Open `http://127.0.0.1:17400`. To sign in, paste the instance token, which you print on the server:

```sh
atreon --config ~/.config/atreon/prod.toml instance token
```

The browser remembers the token. The [desktop app](desktop-app.md) opens the tunnel for you.

## 3. Set up an agent

Open **Agents**. Each agent shows whether it is installed and signed in:

- **Install** runs the vendor's official installer on the server.
- **Sign in** runs the agent's own login in a terminal: open the link it shows and paste back the code.

## 4. Add a repository

Open **Repositories** and clone a repository by its URL. The server clones it with its own Git credentials, so SSH keys or credential helpers must be set up for the service user.

### Edit a connected repository

Open **Repositories** and click the pencil next to the repository. Set the local **Repository ID** or use **Read from GitHub** to preview the current name, origin URL and default branch. GitHub lookup requires a github.com HTTPS or SSH URL and the GitHub CLI signed in as the service user. Check the owner and URL before saving. A manual ID change keeps the existing remote.

Choose a base branch for future rooms and pre-rooms. Use **Fetch branches** if a branch is missing. **Use origin/HEAD** restores the default recorded in the clone. Existing room branches and base commits stay in place.

Before renaming, stop agents and consoles in every affected room. **Save** moves the base checkout and each repository subfolder, including local changes. The room folder keeps its name. Reopen editors using the new path. An agent that ties its history to the old path may need a new session. If this repository supplies server updates, change the instance's update source first.

## 5. Create a room and start an agent

1. Click **+** next to *Rooms* and give the room a title and a type (feature, bug, task or hotfix).
2. Pick one or more repositories. Atreon creates a branch (for example `feat/fix-login`) and a worktree for each repository. To continue work on a branch that already exists, choose **Existing branch** and pick it from the list.
3. In the room window, choose an agent and click **Start**.

The agent opens in a terminal, with a console below it. Work with it as you would locally. You can close the browser at any time: the agent keeps running, and the room in the left panel takes you back to it.

## 6. Finish

When the work is done, open the room window:

- **Close room** stops new sessions and keeps everything.
- **Release** removes the worktrees after safety checks. Your branches are kept.

See [Concepts](concepts.md) for what each step keeps and removes.
