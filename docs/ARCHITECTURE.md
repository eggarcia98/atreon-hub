# The server owns execution; clients can disconnect

The backend is Rust: Axum for HTTP/WebSocket and Tokio for asynchronous I/O and process supervision. The client is a Svelte 5 / Vite web UI. It runs in any modern browser on Windows, macOS or Linux, reached through an SSH tunnel; a Tauri 2 desktop app opens the tunnel itself and shows the UI each instance serves (see [desktop app](DESKTOP_APP.md)). Desktop-only helpers are optional and never required for core workflows.

## One server process per instance

The MVP ships one versioned binary, `atreon`, with these subcommands:

- `serve`: the long-running server. It contains the HTTP API, the run supervisor, room and storage services, and the native adapters. It also serves the built web UI, with `Cache-Control: no-cache` so browsers and the desktop app revalidate it and show an upgrade at once.
- `finding add`: a short-lived command used by operators or agents to record a finding (see [storage design](STORAGE_DESIGN.md#room-local-findings)).
- `instance init` / `instance check`: create and validate an instance configuration and managed root.

The API and the supervisor are separate **modules** with a narrow internal interface, so they can later be split into separate processes without redesign. In the MVP they share one process: closing the client or the SSH tunnel never stops an agent, but restarting or crashing `serve` ends its agents, and their runs are marked `interrupted`. This is the same trade-off a desktop daemon makes and is acceptable for the first version.

| Module | Owns | Does not own |
|---|---|---|
| Web client | Room UI, terminal rendering (xterm.js), user intent, connection profile and token | Ubuntu paths, agent credentials, authoritative state |
| API | Token authentication, validation, queries, mutations, terminal WebSocket | Process lifetime, provider decisions |
| Supervisor | Runs, PTYs, process groups, terminal emulator state, output logs, exit status | Model calls, approval decisions |
| Workspace and storage | Git clones and worktrees, SQLite, room-private files, startup reconciliation | Agent-authored state transitions |
| Native adapters | Launch argument vectors, anchor and extra directories, native session IDs, version reporting | Room allocation, Git cleanup |

A **PTY** (pseudo-terminal) is the virtual terminal device that makes a program like Claude Code believe it runs in a real terminal window. The supervisor owns one PTY per run.

### Child process lifetime

Agents are started in their own session and process group, with the PTY as their controlling terminal. The supervisor sets `PR_SET_PDEATHSIG` on each direct child; this Linux setting asks the kernel to kill the child when its parent dies. Linux ties it to the parent *thread*, not the process, so every agent is spawned from one dedicated thread that lives exactly as long as the supervisor. Closing the PTY also sends a hang-up signal to the agent. Together these make agents end when `serve` ends. Descendants that detach themselves can survive; this is a documented MVP limitation, removed by the cgroup-based hardening below.

The supervisor waits for a process to exit without reaping it (`waitid` with `WNOWAIT`) and records the outcome under the run's lock before reaping. Stop only signals the process group while the leader is unreaped, so the group ID cannot have been reused by an unrelated process.

The pre-exec step that makes the PTY the controlling terminal requires `unsafe` Rust. The workspace denies `unsafe` code; this block in `crates/atreon-runtime/src/pty.rs` is the only exception and documents why it is sound.

## Connection and trust

- Bind the server to loopback only (`127.0.0.1`). Clients reach it through SSH local forwarding.
- The optional room docs site listens on a second loopback port, without a token, and serves only read-only pages of room plans (no API, terminals, files or state changes). It is meant to be published only behind an authenticating proxy such as Cloudflare Access; see [room docs](ROOM_DOCS.md).
- Every API request carries the instance's **bearer token**: a long random secret stored in the instance `config.toml`, sent in the `Authorization` header. Browsers cannot set headers on WebSocket connections, so the terminal WebSocket authenticates with the token in its first message and is closed if that message is missing or wrong. Static UI assets need no token.
- The browser UI keeps the token in `localStorage`. Browser storage is separated by origin, and the origin includes the port, so the production (`127.0.0.1:17400`) and development (`127.0.0.1:17401`) profiles never see each other's token. No cookies are used. That removes the need for CSRF protection: CSRF is an attack in which another website open in the browser triggers requests that automatically carry the user's cookies.
- Run the server and agents as the instance's non-root service user. Keep provider credentials on the server, out of API payloads, logs and handoff text. Never transmit client credentials to an agent.
- Launch tools by absolute executable path with an explicit argument vector and a controlled environment. Never build shell command strings from room names, refs, paths or prompts.
- Treat repository content, terminal escape sequences and agent output as untrusted data. Do not expose the managed root as a general file server.
- See the [trust model](PROJECT_SPEC.md#trust-model): agents can reach the server and use the service user's files. This is accepted for the MVP.

## HTTP API

All endpoints are under `/api/v1` and return JSON. Errors have the shape `{"error": {"code": "...", "message": "..."}}` with codes such as `unauthorized`, `not_found`, `invalid_input`, `conflict`, `release_blocked`, `git_error`, `invalid_finding`, `invalid_handoff`, `handoff_empty`, `handoff_changed`, `forbidden`, `read_only`, `too_large`, `not_text` and `file_changed`.

| Endpoint | Purpose |
|---|---|
| `GET /instance` | Instance name, ID and version; the client shows it and confirms the profile |
| `GET, POST /repositories`, `DELETE /repositories/{id}`, `POST /repositories/{id}/fetch`, `GET /repositories/{id}/branches`, `POST /repositories/{id}/retry` | Catalog: list, clone, remove (refused while a room uses it), explicit fetch, the local and `origin/*` branches a room could continue (with whether each is checked out), retry a failed clone with an optional new URL |
| `GET, POST /rooms`, `GET /rooms/{id}` | List, create (provision) and inspect rooms |
| `POST /rooms/{id}/close`, `/reopen`, `/retry` | Lifecycle transitions |
| `GET /rooms/{id}/delete-plan`, `DELETE /rooms/{id}` | What deleting a room removes, keeps and is blocked by; then deletion, confirmed with the room ID; `stop_runs` stops the running agent and console first |
| `GET /rooms/{id}/release-plan`, `POST /rooms/{id}/release` | Release checks (read-only), then removal |
| `GET /tools` | Available tools with version, tested status, credentials presence and supported modes |
| `GET, POST /tools/{name}/sign-in`, `POST /tools/{name}/sign-in/stop` | An agent's native sign-in in a terminal outside any room: not recorded and not logged; attach with the terminal WebSocket of its run ID |
| `GET, POST /tools/{name}/install`, `POST /tools/{name}/install/stop` | An agent's official installer, run the same way as a sign-in; refused when the agent is already installed ([installing](AGENT_ADAPTERS.md#installing)) |
| `GET, POST /skills` | Global skill folders per agent, and each skill with its description, locations and the agents that see it; add a skill (`name`, `description`, `body`, `tools`) to the chosen agents' folders, never replacing one |
| `GET, PUT, DELETE /skills/{name}` | A skill with every copy and a version; save its description and instructions to every copy and set which agents have it; delete every copy in the service user's home (both refused if a copy changed since) |
| `GET, POST /rooms/{id}/runs` | List runs; launch a tool (`tool`, `anchor`, `scope`, `agent_instructions`, optional confirmed `handoff_prompt`) or resume a session (`resume_session`), with an idempotency key |
| `GET /rooms/{id}/sessions` | Sessions with tool, anchor, scope, native ID and last run |
| `GET /rooms/{id}/sessions/titles` | The title each agent gave its conversations, by session ID (display only) |
| `GET /activity` | What each live run appears to be doing (`working`, `waiting`, `idle`), by run ID, from terminal timing only |
| `POST /runs/{id}/seen` | The operator opened or interacted with the run's view; finished work stops waiting for review |
| `POST /runs/{id}/paste?name=` | Save an image pasted into the run's terminal (no `name`; PNG, JPEG, GIF or WebP by content) in the room's `.atreon/uploads/screenshots/`, or a file dropped or pasted there (`name`, any kind, the name reduced to letters, digits, `.`, `_` and `-`) in `.atreon/uploads/files/`; at most 20 MiB, always a new file (0600). Returns its absolute path |
| `GET /pull-requests` | The newest pull request of each room branch, read with `gh` (cached for a minute; read-only) |
| `GET /integrations` | Which integrations are set up; Azure DevOps organization and project, never the token |
| `PUT /integrations/azure-devops`, `DELETE …` | Save (the token may be left out to keep the saved one) or remove the Azure DevOps settings; saving writes the global `atreon-azure` agent skill and removing deletes it |
| `POST /integrations/azure-devops/test` | Test settings without saving them; returns the project's work item types |
| `GET /rooms/{id}/azure`, `POST …` | The room's linked work items (a snapshot each); add a link by ID, with or without its descendants |
| `DELETE /rooms/{id}/azure/{item}` | Remove one link |
| `POST /rooms/{id}/azure/refresh` | Read every linked work item again |
| `GET /files/places` | Where the file explorer starts: the managed root (`home`), the rooms folder and the agents' configuration folders that exist |
| `GET /files/list?path=` | One folder by absolute path (`~` is the service user's home): its entries (folders, then files, with sizes; at most 5,000), its `parent` while that is still in the explorer, and whether files there are `writable`. `.git` and, in agent folders, credential-like names are left out |
| `GET /files/file?path=` | A file: its text and a `version` when it is UTF-8 text of at most 2 MiB, else only its kind (`binary`, `too_large`) and size |
| `PUT /files/file` | Replace an existing text file (`path`, `version`, `content`) atomically, keeping its mode; `file_changed` (409) when it is no longer the loaded version. No create, delete or rename |
| `POST /files/download` | Check a file, a folder or a whole room (`{path}`) and return a one-time link, valid for a minute |
| `GET /files/download/{ticket}` | Serve that link once, without the token: the file, or a folder as a ZIP archive, streamed so the browser saves it as it arrives |
| `GET /files/search?path=&q=` | Files and folders under a folder (or a room) whose name contains `q`, ignoring case; at most 200 results after looking at 50,000 entries |
| `POST /files/upload?dir=&name=&replace=` | Add a file (the raw body, at most 512 MiB) to a folder that can be edited; `name` may include subfolders, which are created; `file_exists` (409) unless `replace` is true. Written to a temporary file in the folder, then linked in (new) or renamed over (replace) |
| `POST /rooms/{id}/console` | Open the room's console (a shell in the worktree `anchor`, beside the agent run), with an idempotency key; one per room |
| `GET, POST /rooms/{id}/findings` | Valid findings plus invalid files with reasons; create a finding (`origin: operator`) |
| `POST /rooms/{id}/findings/{finding}/status` | Change a finding's status |
| `POST /rooms/{id}/handoff/preview` | The exact first message, generated from the room plan, that a new session (or the session given) would receive for a tool, anchor and scope |
| `GET /runs/{id}`, `POST /runs/{id}/stop` | Inspect and stop a run |
| `GET /runs/{id}/terminal` | Terminal WebSocket (protocol documented in `crates/atreon-api/src/terminal.rs`) |

### File explorer boundaries

The file explorer (`crates/atreon-api/src/files.rs`) takes absolute paths and maps each one to an area before touching the file system; anything else is refused. The areas are the managed root itself, `<root>/rooms` and each room folder `<root>/rooms/<room folder>` (listings built by the server from the room records, never read from disk, and holding no files), a room's worktree (read and write), a room's `.atreon/` (read-only) and the agents' configuration folders. A path may name the configured location or its real one (after links). Paths with `..`, `.`, empty segments or NUL are rejected; a trailing `/` is ignored and a leading `~` means the service user's home. The path is resolved with every symlink followed, and the resolved path must still be inside the root and pass the same name rules, so a link cannot reach a hidden name or leave its area. The instance data directory (database, lock, settings), the base checkouts under `<root>/repositories` and the instance config file are refused even if an area contained them. In the agent folders only a few entries are visible: `CLAUDE.md`, `settings.json`, `agents/` and `commands/` in `~/.claude`; `AGENTS.md` and `config.toml` in `~/.codex`; all of `~/.config/opencode` (or `$XDG_CONFIG_HOME/opencode`). Names that look like credentials are hidden and unreadable there: `.credentials.json`, `auth.json`, `.env*`, `*.pem`, `*.key` and any name containing `token`, `credential` or `secret`. Folder downloads and search walk the folder with the same rules: hidden names and the instance's files are left out, symlinks are kept only when they point to a file inside their area, and linked folders are skipped so a walk cannot loop. Archives are stored without compression and without ZIP64 (at most 60,000 entries and 3.5 GiB). A download link is random (192 bits), single-use and expires after a minute; it names what was checked when it was made. Uploads follow the same name rules as listings, for every subfolder too, (no `.git`, no credential-like names in agent folders, only the listed entries at the top of an agent folder) and are refused in read-only areas. Writes are serialized, check the version (a hash of the content) and replace the file through a temporary file and a rename, so a hard link to the old file keeps the old content. Between resolving a path and opening it the file system can change; the opened file is checked to be the resolved regular file, which narrows but does not close that window.

Blocking work (Git, SQLite, process control) runs on a blocking thread pool, never on the async request threads. Workspace operations are serialized by one lock per server.

## Port forwarding

Use an SSH local forward from the client machine; OpenSSH ships with Windows 10 and later, macOS and Linux. For example, with the production instance on server loopback port 7400 and a dev server on 3000:

```sh
ssh -N -o ExitOnForwardFailure=yes \
  -L 127.0.0.1:17400:127.0.0.1:7400 \
  -L 127.0.0.1:13000:127.0.0.1:3000 user@server-host
```

Open the hub at `http://127.0.0.1:17400` and the dev service at `http://127.0.0.1:13000` on the client. On a tailnet, replace `server-host` with the Tailscale name or address. Tailscale is an alternative network path, not a reason to bind either service publicly. Keep SSH host-key checking enabled. A successful forward does not prove that the remote service is listening; the UI checks reachability separately. The server lists the TCP ports each room's processes listen on (`GET /rooms/{id}/ports`, read from `/proc`: listening sockets of processes that descend from one of the room's live runs or work inside the room folder). The desktop app can forward one of them to the same port on the client (see [desktop app](DESKTOP_APP.md#port-forwarding)); in a browser the UI shows the matching `ssh` command. The manager never changes firewalls, and a process that leaves the room (a new session in another folder) is not listed.

See [OpenSSH local forwarding](https://man.openbsd.org/ssh#L) and [Tailscale SSH](https://tailscale.com/kb/1193/tailscale-ssh).

## Deployment boundary

The source checkout is separate from both managed roots. Production and development use distinct Linux users, configurations, ports, databases, Git clones, tokens and native agent state. See [installation and deployment](INSTALLATION_AND_DEPLOYMENT.md).

## Future hardening

These items are planned after the first functional UI ↔ server version. They are not MVP requirements.

| Item | What it adds |
|---|---|
| Split `serve` into `api` and `runtime` processes | Restarting or upgrading the API no longer interrupts agents. Requires a Unix socket between the two, peer-credential checks (`SO_PEERCRED`, a Linux socket option that reports which user is on the other end) and a protocol version check. |
| systemd `KillMode=control-group` for the runtime | A *cgroup* is a kernel group that contains a process and all its descendants. systemd can then stop every agent process and confirm it, replacing the best-effort `PR_SET_PDEATHSIG` approach. |
| Agent confinement with Landlock | Landlock is a Linux kernel feature that lets a process restrict, without root, which directories it and its children can access. Limit agents to the anchor, the selected worktrees and their native state, excluding `.atreon/`, other rooms and the database. |
| Per-client revocable tokens, OS credential-store storage | Revoke one device without rotating the instance token. |
| Origin and `Host` header checks | Defense against DNS-rebinding style access from a browser. |
| Hardened Git invocation by the manager | Run Git with hooks disabled and risky repository config overridden, so content written by an agent into `.git/` cannot run code through the manager. |
