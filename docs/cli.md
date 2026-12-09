# Command line

The `atreon` command runs the server, manages instances, and does from a terminal what the web UI does. Run `atreon <command> --help` for every option.

Most commands need the instance's configuration file. Pass it with `--config <path>`, or set `ATREON_CONFIG`. Agents launched by the hub already have `ATREON_CONFIG` set, so they can run `atreon finding`, `atreon plan` and `atreon azure` directly. These commands find the room from the current directory; from anywhere else, pass `--room <id>`.

| Command | What it does |
|---|---|
| `atreon repo clone \| fetch \| list \| retry \| remove` | Manage the repository catalog |
| `atreon room create \| list \| show \| retry \| close \| reopen \| release \| delete` | Create and manage rooms; `release` and `delete` only check unless given `--confirm` |
| `atreon room create --existing-branch --branch <name>` | Create a room that continues an existing branch |
| `atreon finding add \| list` | Record or list a room's findings |
| `atreon plan show \| overview \| add \| set \| check \| question \| answer \| source \| section \| log \| next` | Read and update the room plan ([Room docs](room-docs.md)) |
| `atreon azure item \| comments \| link \| unlink \| show \| refresh \| comment` | Azure DevOps work items ([Azure DevOps](azure-devops.md)) |
| `atreon instance init \| check \| token \| active-runs` | Create, validate and inspect an instance |
| `atreon serve` | Run the server (systemd does this for installed instances) |
| `atreon install \| upgrade \| uninstall` | Install and maintain an instance as a service (with `sudo`) |
| `atreon backup` | Back up the database and configuration |

Example: record a finding from inside a room's worktree.

```sh
atreon finding add --type bug --severity high \
  --title "Token not refreshed" --body "The refresh token expires before renewal." \
  --location src/auth.rs:42
```
