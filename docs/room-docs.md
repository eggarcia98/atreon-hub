# Room docs

Every room keeps a **plan**, and the **room docs site** shows all of them as read-only pages. You can publish the site on your own domain, so you can follow the work from anywhere.

## The plan

A plan holds:

- a summary and scope;
- work items (up to three levels) with status, estimate, files and checks;
- open questions and their answers, sources, and free sections;
- next steps;
- a log of progress, decisions, deviations and incidents.

Agents keep the plan with the `atreon plan` command, run from inside the room. Each command changes only what it names, so two agents never overwrite each other. Work is never deleted: an item taken out of scope is marked *dropped*, and the log only grows.

```sh
atreon plan show
atreon plan overview --summary "Fix the login timeout" --in "Token refresh" --out "SSO"
atreon plan add T1 --title "Renew the token before expiry" --estimate 2 --check "Unit test passes"
atreon plan set T1 --status done --note "Merged in #42"
atreon plan question "Keep the old endpoint?" --proposal "Yes, for one release"
atreon plan answer Q1 "Yes"
atreon plan log --kind decision --title "Use a refresh margin of one minute"
atreon plan next --step "Deploy to staging"
```

Run `atreon plan --help` for every option. Long text can be read from standard input with `-`.

## Turn on the site

Add a `[docs]` section to the instance configuration and restart the service:

```toml
[docs]
port = 7402                                # loopback only; not the main port
public_url = "https://rooms.example.com"   # optional: where readers reach it
```

The site lists every room with its progress, and each room has a page. The web UI then shows a *Room docs* link in the left panel.

On a room page, expand **Jump to active work** to go straight to any *To do* or *In progress* item, including nested steps. The list appears when there are matching items. Select **↑ Top** to return to the start of the page.

To point that link at another URL, such as the public hostname of a reverse proxy or tunnel in front of the site, set it in **Settings → Room docs link**. Only the link changes: the site still listens on its `[docs]` port, and the config file is not written. Clear the field, or click **Use default URL**, to go back to the `[docs]` URL.

The site is read-only. It runs no scripts, loads nothing from other sites, and has no login of its own. It does show room titles, branch names, file paths, plan text and open findings. **Never publish it without a login in front of it.**

## Publish it with Cloudflare

Cloudflare Tunnel connects your server outward to Cloudflare, so no port is opened. Cloudflare Access asks readers to log in first. Both are free for small teams; you need a domain whose DNS is on Cloudflare.

Set up the login before the hostname, so the site is never public:

1. **Turn on the site** (above). Check it with `curl -s http://127.0.0.1:7402/` on the server.
2. **Activate Zero Trust** in the Cloudflare dashboard (Free plan).
3. **Create a policy:** Zero Trust → Access → Policies → Add a policy. Use action *Allow*, then under *Include* choose *Emails* and list who may read. Never use *Everyone* or *Bypass*.
4. **Create the application:** Access → Applications → Add an application → *Self-hosted*. Set the hostname (for example `rooms.example.com`) and assign only that policy. Keep the *One-time PIN* login.
5. **Install `cloudflared`** on the server:

   ```sh
   sudo mkdir -p --mode=0755 /usr/share/keyrings
   curl -fsSL https://pkg.cloudflare.com/cloudflare-main.gpg | sudo tee /usr/share/keyrings/cloudflare-main.gpg >/dev/null
   echo 'deb [signed-by=/usr/share/keyrings/cloudflare-main.gpg] https://pkg.cloudflare.com/cloudflared any main' | sudo tee /etc/apt/sources.list.d/cloudflared.list
   sudo apt-get update && sudo apt-get install cloudflared
   ```

6. **Create the tunnel:** Networks → Tunnels → Create a tunnel → *Cloudflared*. Run the `sudo cloudflared service install <token>` command it shows on the server. The token is a secret, so paste it only there.
7. **Add the route:** Add route → *Published application*. Use exactly the hostname from step 4, with service type *HTTP* and URL `127.0.0.1:7402`.
8. **Set `public_url`** to `https://<hostname>` and restart the service.
9. **Check it:** `curl -sI https://<hostname>` must redirect to `…cloudflareaccess.com`. A private browser window must ask for the email code, and an address that is not listed must be refused.

Any other reverse proxy works too, as long as it requires a login. Never expose the main port (7400): it starts agents and reads files.

## Limitations

- The plan is edited with `atreon plan`, not yet from the web UI.
- The site has no search.
