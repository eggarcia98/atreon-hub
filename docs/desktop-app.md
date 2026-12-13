# Desktop app

The desktop app opens the SSH tunnel for you and gives each instance its own window. The window shows the UI the instance itself serves, so it is always the same version as the server and never needs updating with it. The server's **Updates** page works in the app too.

> The app is in testing on macOS. It is not signed or notarized yet.

## Connect

1. Add a **profile** with:
   - a name;
   - an SSH host (an alias from `~/.ssh/config`, or `user@host`);
   - the instance's port on the server (for example `7400`);
   - a free local port (for example `17400`).
2. Click **Connect**. The app opens the tunnel and a window with the instance's UI. Sign in with the instance token.
3. **Closing the window ends its tunnel**, and quitting the app ends them all. Agents keep running on the server.

If the connection drops during sleep or a network change, leave the instance window open. The app retries its SSH connection automatically and the open terminal reconnects when the server is reachable again. The launcher shows **Reconnecting…** during retries. Closing the instance window stops its retries.

SSH runs without prompts. Your key must be loaded in the SSH agent (on macOS, `ssh-add --apple-use-keychain`), and the server's host key must already be accepted: connect once with `ssh <host>` from a terminal.

## Forward a port

The **Ports** panel lists the ports the current room listens on. **Forward** opens one on your computer at the same number, so a dev server an agent started opens at `http://127.0.0.1:<port>/` in your own browser. If the port is busy on your computer, the app offers another one. Forwards end when you stop them or close the window.

## Security

- The app stores no keys, passwords or tokens. Profiles are saved in its settings folder.
- Tunnels listen only on `127.0.0.1`.
- Instance windows can only manage port forwards to their own server. That means a server page could open a forward from its own server to your computer's loopback, which is an accepted risk of the feature.

## Build from source (macOS)

Requirements: Xcode Command Line Tools, Rust and pnpm.

```sh
pnpm install
pnpm desktop:build    # Atreon.app and a .dmg under apps/desktop/src-tauri/target/release/bundle/
```

The first time, open the app with right-click → **Open**, or allow it in *System Settings → Privacy & Security*.

## Limitations

- macOS only so far; no Windows build or tray icon. The app does not update itself: rebuild it from source to update it.
- SSH that needs a password, or a key passphrase that is not in the agent, fails with ssh's message.
- One window per instance.
