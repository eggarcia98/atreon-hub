# Desktop app

The desktop app (`apps/desktop`, Tauri 2) gives each instance its own window and opens the SSH tunnel for you. It is a thin shell: the window shows the web UI that the instance itself serves, so the app never needs updating when the server does, and nothing in the UI is desktop-only.

## How it works

```text
 Your computer                                    Server
┌────────────────────────────┐   ssh -N -L      ┌──────────────────────────┐
│ Launcher: profiles         │ ───────────────▶ │ atreon serve 127.0.0.1:  │
│ Window "Atreon · prod" ────┼─ 127.0.0.1:17400 │   7400 (prod)            │
│ Window "Atreon · dev"  ────┼─ 127.0.0.1:17401 │   7401 (dev)             │
└────────────────────────────┘                  └──────────────────────────┘
```

1. The **launcher** lists connection profiles. A profile has a name, an SSH host (an alias from `~/.ssh/config` or `user@host`), the instance's port on the server and a local port on this computer.
2. **Connect** runs `/usr/bin/ssh -N -T -o BatchMode=yes -o ExitOnForwardFailure=yes -o ServerAliveInterval=30 -L 127.0.0.1:<local>:127.0.0.1:<server> -- <host>`. It waits up to 25 s for the local port to open; if `ssh` exits first, its last message is shown.
3. The app opens a window at `http://127.0.0.1:<local>/?launch=<time>`: the instance's own UI. The changing query makes the window fetch the page from the server, never from its cache, so an upgraded instance shows its new UI on the next connect; an open window follows upgrades by itself (see [UI updates](UI_DESIGN.md#ui-updates)). Sign in there with the instance token, as in a browser. The token is kept in that window's storage for that local port, so each profile keeps its own.
4. **Closing the window ends its tunnel**; quitting the app ends them all. Agents keep running on the server, exactly as when a browser tab closes.
5. **Connect** on a profile that is already open brings its window to the front. If its tunnel has dropped (sleep, network change), it opens a new one and reloads the window.

Links to anything other than the instance (a pull request, documentation) open in the default browser.

## Port forwarding

The **Ports** panel at the bottom of the left panel lists the ports the room in view listens on, on the server. **Forward** starts `ssh -N -L 127.0.0.1:<port>:localhost:<port>` to the same SSH host as the window, so a dev server an agent started opens at `http://127.0.0.1:<port>/` on this computer, with your own browser and its developer tools. `localhost` on the server reaches services on IPv4 or IPv6 loopback. When the port is taken on this computer, the panel offers another one (the port plus 10000). Forwards end when you stop them, close the window or quit the app. A port listening on more than loopback on the server is marked: it is reachable without the tunnel too.

## Security

- The app stores no keys, passwords or tokens. SSH uses your agent and `~/.ssh/config`; `BatchMode=yes` means it never prompts, so keys must be loaded in the agent (for example `ssh-add --apple-use-keychain` on macOS). Host-key checking stays on.
- Profiles are saved as JSON in the app's settings folder (`~/Library/Application Support/dev.atreon.hub/profiles.json` on macOS).
- The tunnel listens on `127.0.0.1` only.
- Only the launcher can use the app's commands (list, save, connect). Instance windows show server pages, which are data, not authority. The one exception is port forwarding: a capability for `http://127.0.0.1:*` pages in `instance-*` windows allows only `forward_port`, `list_forwards` and `close_forward`, and each command also checks the calling window. A window forwards only to its own profile's SSH host, only ports 1024–65535, and listens only on `127.0.0.1`. A server page could therefore open forwards from its own server to this computer's loopback; that is the accepted risk of the feature. Every other command and Tauri's own APIs stay closed to instance windows.

## Build (macOS)

Requirements: Xcode Command Line Tools (`xcode-select --install`), Rust (rustup) and pnpm with Node as in the root `package.json`.

```sh
pnpm install
pnpm desktop:dev      # run from source
pnpm desktop:build    # Atreon.app and a .dmg under apps/desktop/src-tauri/target/release/bundle/
```

Both commands first generate the platform icons from `apps/desktop/app-icon.png`. The build is not signed or notarized: the first time, open it with right-click → Open, or allow it in System Settings → Privacy & Security.

On Linux the build also needs WebKitGTK and its tools (`pkg-config`, `libwebkit2gtk-4.1-dev`, `librsvg2-dev`, `libssl-dev`, `build-essential`).

## Limitations

- **Not yet compiled.** The first version was written on the server, which lacks the desktop system libraries; its first build and run happen on macOS. The Tauri APIs used were checked against the tauri 2.13 documentation.
- SSH that needs a password, a passphrase not in the agent, or an interactive host-key confirmation fails with ssh's message. Connect once from a terminal (`ssh <host>`) to accept the host key.
- A local port already in use (for example by a tunnel you opened yourself) is refused rather than reused.
- One window per instance. A dropped tunnel is not reopened on its own: the window shows the UI's connection error until you press **Connect** again.
- Port forwarding was written on the server, which cannot build the desktop app; the capability URL pattern was checked against tauri-utils 2.11, but the first build and run of the forwards happen on macOS.
- No code signing, notarization, auto-update, tray icon or Windows build yet.
