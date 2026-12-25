# Device simulator

Try a web app on a simulated phone, from your computer or your own phone. The phone runs in Google Chrome on the server, so `localhost:<port>` is the server's own dev server. There is no port to forward.

## Set it up

You need a server with Debian or Ubuntu on amd64, and `curl`. Tested with Google Chrome 159 on Ubuntu 24.04.

1. Open **Integrations** and find **Device simulator**.
2. Click **Install Chrome**. A terminal downloads Google's package and installs it for the whole server. `sudo` asks there for the password of the service user; Atreon does not store it.
3. Turn the simulator on. It is off by default.

If the service user cannot use `sudo`, install Chrome from an administrator's shell:

```sh
curl -fLo /tmp/chrome.deb https://dl.google.com/linux/direct/google-chrome-stable_current_amd64.deb
sudo apt install /tmp/chrome.deb
```

## Use it on a computer

1. Open a session and choose **Devices** in the right panel, beside Explorer and Changes.
2. Enter an address, such as `localhost:3000`, and press Enter.
3. Choose **iPhone 16** or **Pixel 9**. Click to tap, drag or scroll to swipe, and type with your keyboard.

- **Back** on a page opened in a new tab, with nothing to go back to, closes it.
- **PWA mode** shows the app as if it were opened from the home screen, and reloads the page.
- **Clear cache** clears cached files and offline storage, then reloads. Sign-ins are kept.
- **Close device** ends the device and its sign-ins.

## Use it on a phone

Open a session and tap **Devices**. The app covers the screen at your phone's own size. Two floating buttons, which you can drag, open the keyboard and the controls.

**Back to session** leaves the device running. Tap **Devices** to return to it.

## Limits

- **Two devices at once** in the whole instance. A device belongs to the room that opened it. Closing the room closes its devices.
- **It is Chrome, not Safari.** The iPhone profile has the size, touch and identity of an iPhone, but it does not show problems that only Safari has.
- CSS rules under `@media (display-mode: …)` do not see PWA mode. Scripts do.
- File uploads, downloads and inspection tools are not available.
- Devices end when the server restarts.

## Security

Pages in the simulator run on the server. They can send requests to any service on the server or its network, including those that listen only on `127.0.0.1`. Open only sites you trust, and prefer test accounts.

Anyone who can sign in to the hub can see and control the devices.
