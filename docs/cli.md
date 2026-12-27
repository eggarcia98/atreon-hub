# Command line

The `atreon` command runs the server, manages instances, and does from a terminal what the web UI does. Run `atreon <command> --help` for every option.

Most commands need the instance's configuration file. Pass it with `--config <path>`, or set `ATREON_CONFIG`. Agents launched by the hub already have `ATREON_CONFIG` set, so they can run `atreon finding`, `atreon plan`, `atreon proposal`, `atreon scripts` and `atreon azure` directly. These commands find the room from the current directory; from anywhere else, pass `--room <id>` (`atreon scripts` only runs inside a room worktree).

| Command | What it does |
|---|---|
| `atreon repo clone \| fetch \| list \| retry \| remove` | Manage the repository catalog |
| `atreon room create \| list \| show \| retry \| close \| reopen \| release \| delete` | Create and manage rooms; `release` and `delete` only check unless given `--confirm` |
| `atreon room create --existing-branch --branch <name>` | Create a room that continues an existing branch |
| `atreon room create --pre-room` | Create a pre-room: worktrees detached at each base, no branch |
| `atreon room discard --id <id> [--confirm]` | Delete a pre-room and every change in its worktrees; only lists the losses unless given `--confirm` |
| `atreon proposal show \| feedback \| room \| drop-room \| clear` | Read and write a pre-room's proposal (verdict, feedback, rooms to open) |
| `atreon finding add \| list` | Record or list a room's findings |
| `atreon finding list --all-rooms [--repo <id>]... [--status <status>]... [--long]` | Findings of every room, by default for the current room's repositories and open or acknowledged ones |
| `atreon plan show \| overview \| add \| set \| check \| question \| answer \| source \| section \| log \| next` | Read and update the room plan ([Room docs](room-docs.md)) |
| `atreon scripts save [--repo <repo>] --script "<command>" "<engine>" "<description>"... \| --none` | Record a repository's main commands, once a day; the description has at most 4 words |
| `atreon scripts status \| show` | Whether the current repository is due for a review; the recorded scripts of the room |
| `atreon azure item \| comments \| link \| unlink \| show \| refresh \| comment` | Azure DevOps work items ([Azure DevOps](azure-devops.md)) |
| `atreon instance init \| check \| token \| active-runs` | Create, validate and inspect an instance |
| `atreon serve` | Run the server (systemd does this for installed instances) |
| `atreon install \| upgrade \| uninstall` | Install and maintain an instance as a service (with `sudo`); `upgrade` also refreshes the unit files the web UI's Update button needs |
| `atreon backup` | Back up the database and configuration |

Example: record a finding from inside a room's worktree.

```sh
atreon finding add --type bug --severity high \
  --title "Token not refreshed" --body "The refresh token expires before renewal." \
  --location src/auth.rs:42
```

Example: a pre-room agent suggests a room for two findings.

```sh
atreon proposal feedback --verdict worth --summary "Small change; fixes two open findings."
atreon proposal room --title "Harden login" --kind bug --branch fix/harden-login \
  --repo backend --finding <finding id> --finding <finding id> --notes "Both touch the token refresh."
```
