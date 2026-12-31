# Phone

Use Atreon Hub from your phone as a home-screen app. The server stays on `127.0.0.1`. [Tailscale Serve](https://tailscale.com/kb/1312/serve) publishes it as HTTPS to your own devices only. There is no app to install and no SSH client on the phone.

The Tailscale commands were checked with Tailscale 1.104.7 on the server.

## Publish the instance on your tailnet

1. In the Tailscale admin console, under **DNS**, turn on **MagicDNS** and **HTTPS Certificates**.
2. On the server, as a user that can run `tailscale serve`, publish the instance's port:

   ```sh
   tailscale serve --bg 7400
   tailscale serve status
   ```

   `status` prints the address, for example `https://<machine>.<tailnet>.ts.net`. The first request may take a few seconds while the certificate is issued.
3. Limit who can reach it. In the access controls, grant port 443 on the server to your own devices only, for example:

   ```json
   {
     "tagOwners": { "tag:atreon": ["you@example.com"] },
     "grants": [
       { "src": ["you@example.com"], "dst": ["tag:atreon"], "ip": ["tcp:443"] }
     ]
   }
   ```

   Then tag the server with `tag:atreon`.

> **Never use `tailscale funnel`** for Atreon Hub. Funnel publishes the hub to the internet. Anyone who has the token can then run agents as the instance's user. Don't publish the dev server or room docs ports either.

To test a second instance, publish it on another HTTPS port, then remove it when you're done:

```sh
tailscale serve --bg --https=8443 7401
tailscale serve --https=8443 off
```

`tailscale serve reset` removes **every** published port, including production.

## Sign in and add to the home screen

1. Open the `https://…ts.net` address in Safari (iPhone) or Chrome (Android).
2. Sign in with the instance token. Print it on the server with `atreon --config ~/.config/atreon/prod.toml instance token`.
3. Add the hub to your home screen:
   - **iPhone:** tap **Share**, then **Add to Home Screen**.
   - **Android:** tap the menu, then **Add to Home screen** or **Install app**.

The app opens full screen with its own icon. Each address keeps its own token, so `:8443` and the default port sign in separately.

## Get around

- The menu button (**☰**) opens the sidebar: places, rooms, pre-rooms and their sessions. Tap a room to open its running session, or the gear to open the room.
- In a session, **Back** at the top left opens **Overview** and leaves the session running. In a room, Back only hides the room. Stopping a session, closing a room and deleting it always need their own buttons.
- Windows such as **New room** open as sheets from the bottom of the screen.
- In a session, tap **Agent**, **Console**, **Changes**, **Ports** or **Devices** to switch panes. In Changes, tap a file for a unified diff. Use the file or hunk controls to accept or reject changes. Tap **Changes** to get back to the list.
- If another client is typing, tap **Take control** in the bar below the terminal. Tap the keyboard icon to open the on-screen keyboard. Swipe across the key bar for more keys. **Ctrl** applies to the next key. The **y** and **n** buttons type a letter, and **Enter** submits it when the prompt requires it.
- Press and hold a word directly in the terminal, adjust the selection, then choose **Copy**. Tap outside the selection to resume scrolling. If output is changing or the browser does not show its copy menu, tap **Clipboard** in the terminal bar. Press and hold the visible output to select and copy text, even while watching. To paste directly from your device, take control and tap **Paste**. Allow clipboard access if prompted. The button pastes text or a PNG screenshot without adding Enter. Line breaks can run commands in a shell.
- Drag the terminal to scroll back. A wider desktop terminal scales to fit when you watch it from your phone. Tap **Release control** to let an attached desktop take over input and sizing.
- Tap **Ports** in a session to see what is listening. Open the desktop app to forward a port.
- Tap **Devices** to try a web app full screen, when the [device simulator](device-simulator.md) is on.
- Tap the **Browser** tab at the top of the session to use the room's desktop browser, when the [room browser](room-browser.md) is on.

## Limitations

- **Background:** iOS suspends a home-screen app that is in the background, and its terminal connections with it. When you come back, the app reconnects and restores the current screen before showing new output. The reconnect notice stays at the top until the screen arrives. If another client has taken control, tap **Take control** when you are ready to type again.
- **Session sounds:** tap the workspace after opening it to allow a sound when a session needs attention. The app needs to stay open and connected. Your phone can suspend it in the background. See [Session sounds](workspace.md#session-sounds) to mute it.
- **Swipe back:** a home-screen app on iPhone has no swipe-back gesture. Use the **Back** button. In Safari and on Android, the browser's back gesture follows browser history.
- **The token stays on the phone** in the browser's storage, until **Disconnect**. There are no per-device tokens. If you lose the phone, treat the token as leaked. Put a new one (64 lowercase hex characters, for example from `openssl rand -hex 32`) in `auth.token` in the configuration file, then restart the service (`sudo systemctl restart atreon@prod`).
- **Offline:** nothing is cached for offline use. The app needs the connection to the server.
