# Installation, deployment and instance isolation

The GitHub repository is the source project, not an instance. One codebase produces the Ubuntu server and the client. Development and production may run concurrently on the same Ubuntu host but never share mutable state.

## Three execution contexts

| Context | Linux user (example) | Purpose |
|---|---|---|
| Source development agent | The developer's normal user | Edits this repository and runs builds and tests |
| Development instance and its agents | `ai-manager-dev` | Exercises the manager with disposable fixture repositories |
| Production instance and its agents | `ai-manager-prod` | Manages real projects and sessions |

Each instance runs under its own non-root Linux user with its own home directory (`0700`). That keeps native agent state (for example `~/.claude`), Git credentials and instance files apart. The service users are created once by the operator; creating users is a privileged, manual step and never an agent action. The developer's normal user is not given the production token.

## Canonical example

```text
/home/<developer>/development/ai-session-manager/  # source checkout
/home/ai-manager-prod/
  .local/bin/ai-manager                         # installed release
  .config/ai-manager/config.toml
  .local/share/ai-manager/                      # production managed root
    repositories/
    tasks/
    data/manager.db
  .local/state/ai-manager/                      # logs
/home/ai-manager-dev/
  .local/bin/ai-manager                         # development build
  .config/ai-manager/config.toml
  .local/share/ai-manager/                      # development managed root
    repositories/frontend/                      # fixture repository
    repositories/backend/                       # fixture repository
    tasks/task-101/frontend/
    tasks/task-101/backend/
    tasks/task-101/.ai-manager/
    data/manager.db
  .local/state/ai-manager/
```

Paths are examples. The server resolves every absolute path from its explicit configuration, never from the caller's shell or a model.

## Instance contract (MVP)

- `serve` requires `--config <path>`. The config names the instance (`prod` or `dev`), a random instance ID, the managed root, the loopback port (examples: production 7400, development 7401) and the API token. A missing or invalid config stops startup; there is no default instance.
- On startup, refuse to start if the managed root is not absolute and normalized, is a top-level directory, contains a symlink component, is not owned by the current user or is accessible by group or others, or lies inside any Git working tree (an ancestor contains `.git`; this also catches the source checkout). The config's `paths.exclude` list names paths the root must not equal, contain or be contained in, such as the other instance's root and the source checkout. Take an exclusive lock on `data/instance.lock` so two processes cannot use the same instance.
- `config.toml` holds the token, so it must be a regular file owned by the service user with mode `0600`; otherwise startup is refused. `ai-manager instance init` creates it this way and never overwrites an existing file. `ai-manager instance check` validates an instance without changing it.
- The instance ID is stored in `config.toml` and in SQLite on first start; a mismatch stops startup. This prevents pointing a config at the wrong database.
- The API reports the instance name and ID. The client shows it prominently and refuses to continue if it differs from the connection profile.
- Development uses fixture repositories created by a deterministic script, or its own independent clones. Never create development worktrees from a production checkout and never use Git alternates (a Git feature that lets one repository borrow objects from another's directory).
- Routine CI runs as one unprivileged user with temporary roots and a fake agent process. Live provider tests are opt-in and use the development instance only.
- Source development agents work only in the source checkout and never receive production paths, tokens or credentials.

## Running the instances

**Development (MVP milestone 1).** Build from source as the developer and install the result for the development user with `scripts/deploy-dev.sh` (it uses `sudo` only for the install steps and never touches production), then start the server explicitly:

```sh
sudo -u ai-manager-dev /home/ai-manager-dev/.local/bin/ai-manager serve \
  --config /home/ai-manager-dev/.config/ai-manager/config.toml \
  --web-dir /home/ai-manager-dev/.local/share/ai-manager-web
```

`--web-dir` points to a copy of the built UI (`pnpm web:build` produces `apps/web/dist`). Print the token to paste into the UI with `ai-manager instance token`; only the service user can read it. A development build never replaces the production binary.

For UI development, `pnpm web:dev` serves the UI on `127.0.0.1:5173` and proxies `/api` (including the terminal WebSocket) to the development instance; set `AIM_API` to use another address.

**Production (end of MVP).** A local installer (`ai-manager install --instance prod`):

- checks prerequisites (`git` ≥ 2.36 and the native tools);
- creates the directories with owner-only permissions;
- writes `config.toml` with a fresh instance ID and token, and never overwrites existing config or data;
- installs one systemd unit per instance (`ai-manager@prod.service`) running `serve` as the service user.

The installer is idempotent: running it again changes nothing that already exists.

**Upgrade.** Stop production only when no run is active (the server refuses otherwise), take an SQLite online backup plus a copy of `config.toml`, replace the binary, and apply versioned migrations on start. Rollback means restoring the backup together with the previous binary. Uninstall removes the unit and binary only, never repositories, tasks, findings, provider history or databases.

GitHub release artifacts are deferred.

## JavaScript toolchain

pnpm is the only JavaScript package manager in this repository; npm, npx, nvm and corepack are not used. pnpm 12 is a native executable that does not need Node.js to run. Install it once per developer account with its standalone installer, pinned to the version in the root `package.json` (`packageManager`):

```sh
curl -fsSL https://get.pnpm.io/install.sh | env PNPM_VERSION=12.21.0 sh -
```

The root `package.json` pins Node.js through `devEngines.runtime`; `pnpm install` downloads that exact version and records its checksum in `pnpm-lock.yaml`. Packages are stored once in pnpm's content-addressable store and hard-linked into each project, so repeated installs do not duplicate files.

Supply-chain rules live in `pnpm-workspace.yaml` and apply to every install:

| Setting | Effect |
|---|---|
| `minimumReleaseAge: 10080` | Never install a version published less than 7 days ago. |
| `trustPolicy: no-downgrade` | Fail when a package's publishing trust level drops between versions. |
| `blockExoticSubdeps: true` | Only direct dependencies may come from git URLs or tarballs. |
| `strictDepBuilds: true`, `allowBuilds: {}` | Dependency install scripts never run unless reviewed and listed; unreviewed ones fail the install. |

Commit `pnpm-lock.yaml` and install with `pnpm install --frozen-lockfile` in CI. Common commands from the repository root: `pnpm install`, `pnpm web:build`, `pnpm web:check`, `pnpm web:dev`.

## Mac access

Use one connection profile per instance, with distinct Mac loopback ports (for example 17400 → 7400 for production and 17401 → 7401 for development), each with its own token. Forward them over SSH, optionally through Tailscale, with host-key checking enabled. The UI clearly shows which instance it is connected to. No public binding is required.

## MVP acceptance evidence

On the Ubuntu host with both service users:

- Run both instances at once and create a task with the same ID (for example `task-101`) in each. Show separate paths, databases, Git clones and native session files.
- Show that each instance rejects the other's token.
- Show that overlapping roots and a mismatched instance ID stop startup.
- Show that a development rebuild, restart or migration leaves production files unchanged (compare checksums or timestamps).
- Show that installer reruns and an upgrade with backup preserve data.

## Future hardening

| Item | What it adds |
|---|---|
| systemd sandboxing options | `NoNewPrivileges=yes` (agents cannot gain privileges, for example through `sudo`), `PrivateTmp=yes` (a private `/tmp` per instance), `ProtectProc=invisible` (other users' processes are hidden), `ProtectSystem=strict` with explicit writable paths, `UMask=0077`. |
| Separate api/runtime units | Upgrade the API without interrupting agents. |
| Privileged integration VM | Automated proof of identity separation, confinement and cgroup termination in CI. |
| Operator/developer separation | Require a sudo password, or use a separate operator account so the developer's daily user has no path to production. |
| Signed release artifacts | GitHub Releases with checksums and provenance. |
