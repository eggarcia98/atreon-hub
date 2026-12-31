# Room browser

Open web pages in a desktop browser that belongs to the room, from your computer or your phone. It is Google Chrome on the server, so `localhost:<port>` is the server's own dev server. There is no port to forward.

To try an app at a phone's size, use the [device simulator](device-simulator.md).

## Set it up

1. Open **Integrations** and find **Room browser**.
2. If Chrome is missing, click **Install Chrome**. The device simulator uses the same Chrome; its guide has the [requirements and the manual steps](device-simulator.md#set-it-up).
3. Turn the room browser on. It is off by default.

Tested with Google Chrome 159 on Ubuntu 24.04.

## Use it

1. Open a session and choose the **Browser** tab, beside the session tabs.
2. Enter an address, such as `localhost:3000`, and press Enter.
3. Use the page with your mouse and keyboard.

- **Page size.** The page takes the size of the tab. With several people watching, the last one to open or resize the tab sets it; the others see it scaled.
- **New tabs and popups** open on top of the page. **Back** closes one with nothing to go back to.
- **Copy and paste** work with your computer's clipboard, for plain text. If your browser does not allow the copy, a **Copy to clipboard** button appears.
- **Shortcuts.** Ctrl+L goes to the address, Ctrl+R reloads, and Alt+Left and Alt+Right move through the history. On a Mac, use Cmd in place of Ctrl.
- **Leaving the tab** keeps the page open. **Close browser** ends it.

## Use it on a phone

Tap the **Browser** tab at the top of the session.

| Gesture | Does |
|---|---|
| Tap | Click |
| Drag | Scroll |
| Press and hold, then drag | Drag with the mouse, for example to select text |
| Press and hold, then release | Right click |

The keyboard button in the toolbar opens the on-screen keyboard.

## Limits

- **One browser per room, and three rooms at once** in the whole instance. Closing the room closes its browser.
- **Sign-ins are temporary.** They end when you close the browser or the room, turn the room browser off, or the server restarts.
- Date, time and colour pickers do not appear. Type the value instead.
- File uploads, downloads, sound and inspection tools are not available.
- Copying does not work from frames of another site or from pages that draw their own text.
- Shortcuts that your own browser keeps, such as Ctrl+T and Ctrl+N, do not reach the page.
- Agents cannot control this browser.

## Security

Pages run on the server. They can send requests to any service on the server or its network, including those that listen only on `127.0.0.1`. Open only sites you trust, and prefer test accounts.

Anyone who can sign in to the hub can see and control the browser, with its sign-ins.

Cookies and site data stay in Chrome's memory and are not written to disk, where the room's agents could read them. Agents run as the same user, so this is not full isolation.
