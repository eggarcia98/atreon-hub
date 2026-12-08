# Installation, deployment and instance isolation

The GitHub repository is the source project, not an instance. One codebase produces the Ubuntu server and the client. Development and production may run concurrently on the same Ubuntu host but never share mutable state.

## Three execution contexts

| Context | Linux user (example) | Purpose |
|---|---|---|
| Source development agent | The developer's normal user (for example `atreon`) | Edits this repository and runs builds and tests |
| Development instance and its agents | A dedicated user, for example `atreon-dev` | Exercises the hub with disposable fixture repositories |
| Production instance and its agents | By default the developer's normal user; a dedicated user when `--user` is given | Manages real projects and sessions |

The development instance runs under its own non-root Linux user with its own home directory (`0700`), which keeps its native agent state (for example `~/.claude`), Git credentials and instance files apart.

**Security note.** By default `atreon install` runs an instance as the user who invoked it, which is simple but shares that user's environment. As a result:
- the instance's agents use that user's home, Git and SSH credentials, and native tool state (`~/.claude`, `~/.codex`, …);
- source development agents, which run as the same user, can read the production config (including its token), database, repositories and findings.

Instances stay separate in everything the hub controls: managed root, database, port, token and systemd unit. `atreon install --user <name>` installs an instance under a dedicated user instead (and creates it if needed) for full separation.

## Canonical example

```text
/home/<user>/                                   # your user; runs production
  development/ai-session-manager/               # source checkout
  .local/bin/atreon                             # installed release (atreon.prev after an upgrade)
  .local/share/atreon-web/                      # installed web UI
  .config/atreon/prod.toml                      # production config (0600)
  .local/share/atreon/prod/                     # production managed root
    repositories/
    rooms/
    data/manager.db
  .local/state/atreon/prod/backups/             # backups
/home/atreon-dev/
  .local/bin/atreon                             # development build
  .config/atreon/config.toml
  .local/share/atreon/                          # development managed root
    repositories/frontend/                      # fixture repository
    rooms/fix-login/frontend/
    rooms/fix-login/.atreon/
    data/manager.db
/etc/systemd/system/
  atreon@.service                               # shared unit template
  atreon@prod.service.d/10-instance.conf        # user, paths and command of `prod`
```

Paths are examples. The server resolves every absolute path from its explicit configuration, never from the caller's shell or a model.

## Instance contract (MVP)

- `serve` requires `--config <path>`. The config names the instance (`prod` or `dev`), a random instance ID, the managed root, the loopback port (examples: production 7400, development 7401) and the API token. An optional `[docs]` section turns on the read-only room docs site on a second loopback port and names its public address; see [room docs](ROOM_DOCS.md) for publishing it with Cloudflare Tunnel and Access. A missing or invalid config stops startup; there is no default instance.
- On startup, refuse to start if the managed root is not absolute and normalized, is a top-level directory, contains a symlink component, is not owned by the current user or is accessible by group or others, or lies inside any Git working tree (an ancestor contains `.git`; this also catches the source checkout). The config's `paths.exclude` list names paths the root must not equal, contain or be contained in, such as the other instance's root and the source checkout. Take an exclusive lock on `data/instance.lock` so two processes cannot use the same instance.
- `config.toml` holds the token, so it must be a regular file owned by the service user with mode `0600`; otherwise startup is refused. `atreon instance init` creates it this way and never overwrites an existing file. `atreon instance check` validates an instance without changing it.
- The instance ID is stored in `config.toml` and in SQLite on first start; a mismatch stops startup. This prevents pointing a config at the wrong database.
- The API reports the instance name and ID. The client shows it prominently and refuses to continue if it differs from the connection profile.
- Development uses fixture repositories created by a deterministic script, or its own independent clones. Never create development worktrees from a production checkout and never use Git alternates (a Git feature that lets one repository borrow objects from another's directory).
- Routine CI runs as one unprivileged user with temporary roots and a fake agent process. Live provider tests are opt-in and use the development instance only.
- Source development agents work only in the source checkout and never receive production paths, tokens or credentials.

## Running the instances

**Development (MVP milestone 1).** Build from source as the developer and install the result for the development user with `scripts/deploy-dev.sh` (set `ATREON_DEV_USER` if that user is not `atreon-dev`; it uses `sudo` only for the install steps and never touches production), then start the server explicitly:

```sh
sudo -iu atreon-dev /home/atreon-dev/.local/bin/atreon serve \
  --config /home/atreon-dev/.config/atreon/config.toml \
  --web-dir /home/atreon-dev/.local/share/atreon-web
```

`--web-dir` points to a copy of the built UI (`pnpm web:build` produces `apps/web/dist`). Print the token to paste into the UI with `atreon instance token`; only the service user can read it. A development build never replaces the production binary.

For UI development, `pnpm web:dev` serves the UI on `127.0.0.1:5173` and proxies `/api` (including the terminal WebSocket) to the development instance; set `ATREON_API` to use another address.

**Production.** Build from the source checkout, then install with `sudo` from your own account:

```sh
cargo build --release -p atreon
pnpm web:build
sudo target/release/atreon install --instance prod --web-dir apps/web/dist \
  --exclude /home/atreon-dev/.local/share/atreon
```

`install` (add `--dry-run` to print the plan without changing anything):

- refuses to run as root without `--user`, checks `git` ≥ 2.36 and the system tools it uses, and warns about missing native agents;
- runs the instance as the user who invoked `sudo`, or as `--user <name>` (created if missing);
- copies the binary to `~/.local/bin/atreon` and the web UI to `~/.local/share/atreon-web`;
- runs `atreon instance init` as that user (port 7400 by default), which never overwrites an existing config or data;
- writes the unit template `atreon@.service` and the drop-in `atreon@<instance>.service.d/10-instance.conf` (user, `PATH` with the usual per-user tool directories, `ExecStart`), then enables and starts `atreon@<instance>`.

It is idempotent: a rerun keeps the existing binary, web UI, config and data, and only re-enables the service. Print the token with `atreon --config ~/.config/atreon/prod.toml instance token`; follow the service with `systemctl status atreon@prod` and `journalctl -u atreon@prod`. To add environment variables or paths, use `sudo systemctl edit atreon@prod` (a later drop-in overrides this one).

**Backup.** `atreon --config <config> backup` creates a new directory under `~/.local/state/atreon/<instance>/backups/<UTC time>/` with `manager.db` (copied with SQLite's online backup API, consistent while the server runs) and `config.toml`, both `0600`. Back up repositories and room directories with your usual file backup.

**Upgrade.** Build the new version, then run `sudo target/release/atreon upgrade --instance prod [--web-dir apps/web/dist]`. It stages the new binary as `atreon.new` and, as the instance user:

1. refuses while any run is unfinished (`atreon instance active-runs --require-none`), before anything is stopped;
2. takes a backup;
3. stops the service, keeps the old binary as `atreon.prev` (and the old UI as `atreon-web.prev`), installs the new ones and starts the service. Migrations are applied on start.

A run started between the check and the stop is ended by the stop and shown as interrupted afterwards. Rollback: stop the service, restore the backup's `manager.db` and `config.toml`, move `atreon.prev` back to `atreon`, and start it again.

**Uninstall.** `sudo atreon uninstall --instance prod` disables the service and removes its drop-in, the shared template when no other instance uses it, the binary and the web UI. It never removes the config, managed root (repositories, rooms, findings, database), backups or native agent state.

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

## Client access

Any machine with a modern browser and an SSH client can connect: Windows 10 and later (built-in OpenSSH), macOS and Linux. Use one connection profile per instance, with distinct local ports (for example 17400 → 7400 for production and 17401 → 7401 for development), each with its own token. Forward them over SSH, optionally through Tailscale, with host-key checking enabled. The UI clearly shows which instance it is connected to. No public binding is required.

## MVP acceptance evidence

On the Ubuntu host with both service users:

- Run both instances at once and create a room with the same ID (for example `room-101`) in each. Show separate paths, databases, Git clones and native session files.
- Show that each instance rejects the other's token.
- Show that overlapping roots and a mismatched instance ID stop startup.
- Show that a development rebuild, restart or migration leaves production files unchanged (compare checksums or timestamps).
- Show that installer reruns and an upgrade with backup preserve data.

`scripts/acceptance-evidence.sh` collects this evidence. Run it from the source checkout as your normal user while both instances run; it uses `sudo` for the development user and for the install steps, and saves a report with the file snapshots under `~/.local/state/atreon-evidence/<UTC time>/`. Tokens are kept in private temporary files and are never printed or saved.

| Section | How it shows it | What it changes |
|---|---|---|
| Both instances at once | Each answers `/instance` with the ID in its own config; names, IDs and ports differ. | Nothing |
| Tokens | Each instance answers 401 to the other's token and to no token. | Nothing |
| Separate state | Managed roots do not overlap and each config excludes the other's root; the databases are different files; native agent state lives in different homes. | Nothing |
| Startup refusals | A temporary instance of the development user passes `instance check`; the server then refuses to start with a copy of its config whose root lies inside an excluded path, and with one whose instance ID differs from the database's. | A temporary directory under `/tmp`, deleted |
| Development rebuild | Hashes the production binary, web UI, config and systemd files, lists the managed root and hashes the database; runs `scripts/deploy-dev.sh`; you restart the development server; compares again. | The development install |
| Same room ID | Creates repository `acceptance-fixture` (a local fixture) and room 101 in both instances, shows the separate worktrees, then deletes both. | Asks first; production gets the fixture briefly |
| Installer and upgrade | Installs a throwaway instance `evidence` for user `atreon-evidence` on port 7409, creates a room, reruns the installer and upgrades; the config, instance ID and rooms stay the same, a backup is taken and `atreon.prev` kept. It is uninstalled at the end. | Asks first; the user and its data are kept until `sudo userdel -r atreon-evidence` |

Settings such as `ATREON_DEV_USER`, `ATREON_EVIDENCE_ROOM_ID` and `ATREON_EVIDENCE_SKIP` (`build`, `room`, `install`) are listed at the top of the script. Production changes in managed-root entries or in the database are reported, not failed, because production may be in use while the script runs. Limitations: native session files are shown as separate homes only, since no agent is launched; migrations are applied when the development server restarts, but the script does not check that the build had any.

## Future hardening

| Item | What it adds |
|---|---|
| systemd sandboxing options | `NoNewPrivileges=yes` (agents cannot gain privileges, for example through `sudo`), `PrivateTmp=yes` (a private `/tmp` per instance), `ProtectProc=invisible` (other users' processes are hidden), `ProtectSystem=strict` with explicit writable paths, `UMask=0077`. |
| Separate api/runtime units | Upgrade the API without interrupting agents. |
| Privileged integration VM | Automated proof of identity separation, confinement and cgroup termination in CI. |
| Operator/developer separation | Require a sudo password, or use a separate operator account so the developer's daily user has no path to production. |
| Signed release artifacts | GitHub Releases with checksums and provenance. |
