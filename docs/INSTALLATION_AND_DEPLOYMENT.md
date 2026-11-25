# Installation, deployment and instance isolation

The GitHub repository is the source and distribution project, not an instance. One codebase produces the Ubuntu server/runtime and Mac client. Development and production may run concurrently on the same Ubuntu host, but must never share mutable state.

## Three execution contexts

| Context | Identity (example) | Purpose |
|---|---|---|
| Source development agent | Developer's normal Linux user | Edits the AI Session Manager source checkout and runs builds/tests |
| Development instance and its agents | `ai-manager-dev` | Exercises the manager using disposable fixture repositories |
| Production instance and its agents | `ai-manager-prod` | Manages real projects and sessions |

Use distinct non-root Linux accounts for the two installed services, with separate homes and restrictive permissions. The developer and development service must not have routine write or read access to production state, credentials or runtime sockets. Administrative installation and upgrades are explicit privileged operations, not agent capabilities. Do not grant unrestricted sudo or shared writable groups to agents. Directory separation alone is not a security boundary.

## Canonical example

```text
/home/developer/development/ai-session-manager/  # GitHub source checkout
/home/ai-manager-prod/
  .local/bin/ai-manager                         # installed release
  .config/ai-manager/config.toml
  .local/share/ai-manager/                      # production managed root
    repositories/                              # real primary checkouts
    tasks/                                     # real task worktrees and private artifacts
    data/manager.db
  .local/state/ai-manager/                      # instance-owned logs/state as needed
/home/ai-manager-dev/
  .config/ai-manager/config.toml
  .local/share/ai-manager/                      # development managed root
    repositories/test-frontend/                 # disposable primary checkout
    repositories/test-backend/
    tasks/task-101/test-frontend/               # real test worktree
    tasks/task-101/test-backend/
    tasks/task-101/.ai-manager/                  # test findings and session artifacts
    data/manager.db
  .local/state/ai-manager/
```

Paths are examples based on distinct service homes and XDG defaults; resolve absolute paths from explicit configuration, not the caller's shell or an AI model. Runtime sockets and locks live in independent protected runtime directories (for example systemd RuntimeDirectory paths). Native agent stores are separate from manager-owned session artifacts and belong to the corresponding service identity. The source development agent has its own native state under the developer's identity.

## Instance contract

- Require an explicit instance identity and configuration at startup. Example ports: production 7400, development 7401, both on Ubuntu loopback. Use distinct service names, sockets, locks, logs, database files, credentials and forwarding records. Mac connection profiles must visibly identify the target instance; authenticate and verify its identity before mutations.
- Canonicalize and validate roots and existing ancestors before creating files. Reject equal or nested roots, aliases, symlink escapes, shared database files, shared Git common directories, and paths overlapping the source checkout or another instance. Verify ownership and restrictive permissions; fail closed if isolation cannot be established. Check again before destructive operations. Use an exclusive instance lock; never infer production from a missing development config.
- Task IDs are local to an instance. All API, runtime, and client references must carry instance identity or be bound to a verified instance connection. Never resolve a task by ID across instances.
- Use independent Git clones or deterministically initialized fixture repos for development. Never create test worktrees from a production checkout, use shared Git object stores/alternates, or import production credentials or private findings. Fixture creation and cleanup must be deterministic and confined to development. Routine CI uses temporary roots and fake agents; live provider tests are opt-in with separately authorized test credentials.
- Native adapter preflight must validate the effective user, home/config/state paths and supported isolation behavior. Do not share provider-native history, resume IDs, or credentials between contexts. If isolation cannot be verified, disable that adapter in the affected instance; never silently use a global production store. Provider account-level behavior is not guaranteed isolated merely by local files.
- Source development agents work in the source checkout; test execution uses explicit development configuration and a controlled service invocation. Never give a coding agent production paths, secrets or access as a convenience. Production updates require explicit operator approval.

## Installation and release workflow

MVP: document and implement a local installer after approval, with explicit instance selection, prerequisite checks, a versioned compiled binary, restrictive directory initialization, configuration, and separate systemd API/runtime services as appropriate. Build development from source and deploy only to the development identity; do not replace the installed production binary during a development build. The installer must be idempotent and must not overwrite existing configuration or data silently. The source repository contains code, migrations, packaging, scripts, fixtures and documentation, not instance data. Exclude generated state, secrets and build outputs from Git.

Later: publish versioned, architecture-specific artifacts via GitHub Releases and CI, with verified checksums and trusted release provenance. No public installer URL or release infrastructure is assumed to exist yet.

Upgrade production explicitly from a tested release. Verify compatibility, take a consistent SQLite backup and coordinated task/Git/config backup, and apply versioned migrations. Drain or preserve verified live runs according to runtime compatibility; refuse incompatible upgrades while runs are active or uncertain. Rollback requires compatible binaries and schema or a coordinated restore, not blindly replacing a migrated database. Uninstall removes services and binaries by default, not repositories, tasks, findings, provider history or databases. Data deletion is a separate confirmed operation.

## Mac access

Use separate authenticated connection profiles and distinct Mac loopback ports, for example 17400 and 17401. Forward them over authorized SSH/Tailscale to Ubuntu loopback ports 7400 and 7401. Verify host identity and API instance identity. Keep development UI builds separate from the installed Mac client when testing UI changes. No public binding is required.

## Acceptance evidence

Run both instances concurrently using fixtures and separate service identities. Prove that creating identical task IDs does not share paths, database rows, native session references, sockets or Git common directories. Verify development cannot read/write production state, that overlapping/aliased roots are rejected, and that a development restart, migration, cleanup or uninstall leaves production untouched. Verify native state separation for each supported adapter or explicit unavailability. Test installer reruns, backup/restore and non-destructive upgrades with fixtures before production use.
