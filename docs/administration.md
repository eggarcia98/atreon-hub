# Administration

## Instances

Each instance is one systemd service, `atreon@<name>`, with its own:

| | Default for `prod` |
|---|---|
| Configuration (holds the token, mode 0600) | `~/.config/atreon/prod.toml` |
| Data: repositories, rooms, database | `~/.local/share/atreon/prod/` |
| Port, on `127.0.0.1` only | `7400` |
| Backups | `~/.local/state/atreon/prod/backups/` |
| Binary and web UI | `~/.local/bin/atreon`, `~/.local/share/atreon-web/` |

An instance refuses to start if its data folder overlaps an excluded path, sits inside a Git checkout, or belongs to another instance's database. To run a second instance (for example for development), install it with its own name and port. List each instance's data folder in the other's `paths.exclude`, so neither can ever be pointed at the other's:

```sh
sudo target/release/atreon install --instance prod --web-dir apps/web/dist \
  --exclude /home/atreon-dev/.local/share/atreon
```

Useful commands:

```sh
systemctl status atreon@prod
journalctl -u atreon@prod
atreon --config ~/.config/atreon/prod.toml instance token        # print the token
atreon --config ~/.config/atreon/prod.toml instance check        # validate without changing anything
sudo systemctl edit atreon@prod                                   # add environment variables or PATH entries
```

## Upgrade

Build the new version, then:

```sh
atreon --config ~/.config/atreon/prod.toml instance active-runs   # should print 0
sudo target/release/atreon upgrade --instance prod --web-dir apps/web/dist
```

The upgrade does three things:

1. It refuses to run while any agent or console is running.
2. It takes a backup.
3. It replaces the binary and the web UI, keeping the old ones as `atreon.prev` and `atreon-web.prev`, and restarts the service.

Database changes are applied on start, and open browser windows load the new UI by themselves.

**Roll back:**

1. Stop the service.
2. Restore `manager.db` and the configuration from the backup.
3. Move `atreon.prev` back to `atreon`.
4. Start the service again.

## Backup

```sh
atreon --config ~/.config/atreon/prod.toml backup
```

This saves a consistent copy of the database and the configuration while the server runs. Back up the data folder's `repositories/` and `rooms/` with your usual file backup.

## Uninstall

```sh
sudo atreon uninstall --instance prod
```

This removes the service, the binary and the web UI. It never removes the configuration, the data (repositories, rooms, findings, database), the backups or the agents' own state.

## Connecting

The server listens only on `127.0.0.1`; clients connect through an SSH tunnel:

```sh
ssh -N -o ExitOnForwardFailure=yes \
  -L 127.0.0.1:17400:127.0.0.1:7400 \
  -L 127.0.0.1:13000:127.0.0.1:3000 user@server
```

The second `-L` forwards a dev server running on port 3000. Over [Tailscale](https://tailscale.com), use the machine's Tailscale name as the host. Keep host-key checking on. Never bind the hub to a public address.

Use a different local port for each instance (for example 17400 for `prod`, 17401 for `dev`). The browser then keeps each instance's token apart.

## Security

Atreon Hub is a tool for one trusted operator. Know these trade-offs before you use it:

- **Agents run as the instance's user.** They can read that user's files, Git and SSH credentials, the instance configuration (including its token) and the Azure DevOps token. Their own approval prompts are what limits their actions. To keep agents away from your personal account, install with `--user <name>` for a dedicated user.
- **Worktrees share their repository.** An agent that can commit in its worktree can change any branch of that repository.
- **Stopping the server stops its agents.** Their runs are marked *interrupted*; open tabs resume them by themselves.
- **The token is the only key to the API.** Anyone with the token and a tunnel can start agents. Keep the configuration file private.
- **The room docs site has no login.** Publish it only behind one (see [Room docs](room-docs.md)).

What is protected: worktrees are never force-removed, branches are never deleted, your main checkouts are never changed, and instances never share data.
