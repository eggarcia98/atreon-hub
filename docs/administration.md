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

## Update from the web UI

The **Updates** page builds the latest commit of a source branch on the server and installs it, with no command line. It is meant for an instance whose Atreon Hub source is in its own repository catalog, such as the one you develop Atreon with.

**Turn it on once:**

1. Clone the Atreon Hub repository into the catalog (Repositories page), for example as `atreon-hub`.
2. Add this to the instance configuration (`~/.config/atreon/prod.toml`):

   ```toml
   [update]
   repository = "atreon-hub"   # catalog repository ID
   branch = "main"             # branch of origin to build (default: main)
   ```

3. Upgrade one last time from the command line (next section). This installs the service settings the button needs: systemd restarts the server when it exits with code 75 after an update, and a rollback unit runs if the new version fails to start.

**Update:** open **Updates**, click **Check now**, review the new commits, then click **Update**. The server then:

1. exports the commit with `git archive` into `~/.local/state/atreon/<instance>/update/src` (your checkout is only fetched, never changed);
2. builds it with `cargo build --release --locked`, `pnpm install --frozen-lockfile` and `pnpm web:build` (the Cargo target folder is kept, so later builds are faster), and checks that the new binary reports that commit;
3. waits until no agent session or console runs, or stops them if you click **Stop sessions and update** (open tabs resume them after the restart);
4. backs up the database and configuration to `backups/<time>-update`;
5. puts the new binary and web UI in place, keeping the old ones as `atreon.prev` and `atreon-web.prev`, and restarts.

Open pages load the new UI by themselves. The build log is shown live; **Cancel** works until installing starts.

**If something goes wrong:**

- A failed build changes nothing that is installed.
- If the new version fails to start four times in two minutes, the rollback unit puts the previous binary and web UI back and starts it. If the new version had already changed the database, it is restored from the backup taken just before the update; it never served a request, so nothing is lost.
- **Roll back** on the Updates page puts the previous version back on demand. It stops running sessions first.

The button needs the instance to run as its systemd service, with the binary and web UI at the paths `atreon install` uses; the page says why when it is unavailable. Cargo and pnpm must be in the service's `PATH` (the default `PATH` covers `~/.cargo/bin` and `~/.local/share/pnpm/bin`). The service user runs the build, so it must be allowed to download crates and packages.

## Upgrade

Build the new version, then:

```sh
atreon --config ~/.config/atreon/prod.toml instance active-runs   # should print 0
sudo target/release/atreon upgrade --instance prod --web-dir apps/web/dist
```

The upgrade does three things:

1. It refuses to run while any agent or console is running.
2. It takes a backup.
3. It replaces the binary and the web UI, keeping the old ones as `atreon.prev` and `atreon-web.prev`, refreshes the systemd unit files, and restarts the service.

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

This saves a consistent copy of the database and the configuration while the server runs. Back up the data folder's `repositories/` and `rooms/` with your usual file backup. The repositories' script sheets (`data/scripts/`) are left out; agents write them again.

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

To use the hub from a phone, publish it to your own devices with Tailscale Serve. See [Phone](phone.md).

## Security

Atreon Hub is a tool for one trusted operator. Know these trade-offs before you use it:

- **Agents run as the instance's user.** They can read that user's files, Git and SSH credentials, the instance configuration (including its token) and the Azure DevOps token. Their own approval prompts are what limits their actions. To keep agents away from your personal account, install with `--user <name>` for a dedicated user.
- **Worktrees share their repository.** An agent that can commit in its worktree can change any branch of that repository.
- **Stopping the server stops its agents.** Their runs are marked *interrupted*; open tabs resume them by themselves.
- **The device simulator and the room browser open web pages on the server.** They can reach services that listen only on `127.0.0.1` (see [Device simulator](device-simulator.md#security) and [Room browser](room-browser.md#security)). Chrome updates with the server's system packages.
- **The token is the only key to the API.** Anyone with the token and a tunnel can start agents. Keep the configuration file private.
- **A phone keeps the token** in its browser storage, and there are no per-device tokens. Publish the hub with Tailscale Serve to your own devices only, never with Funnel (see [Phone](phone.md)).
- **The room docs site has no login.** Publish it only behind one (see [Room docs](room-docs.md)).

What is protected: worktrees are never force-removed, branches are never deleted, your main checkouts are never changed, and instances never share data.
