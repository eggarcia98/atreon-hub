# Room plans and the room docs site

Every room keeps a **plan**: its scope, the work split into items with status, estimates, files and checks, open questions, sources, free pages and a log of what happened. The room's agents and the operator keep it with the `atreon plan` command. The **room docs site** shows every room's plan as documentation: a list of rooms on the left and one page per room. It is read-only and can be published under your own domain, for example through Cloudflare Tunnel.

## Why data plus a generated page

Since 2026, coding agents are often asked to write plans and status as HTML instead of Markdown, because a page is easier to scan than a long Markdown file. The same discussion found the costs: HTML takes two to three times the tokens to read and edit, it is fragile when several agents edit one file, and HTML an agent wrote can carry scripts or hidden links when it is published. The usual answer keeps a structured or Markdown source and renders HTML from it. Atreon Hub does that:

- Agents and the operator change the plan only through small, validated commands (`atreon plan add`, `set`, `check`, `log`...). Each command changes only what it names, under a lock, so agents never rewrite the whole document and two agents never overwrite each other.
- The server renders the page. Agent text is Markdown: raw HTML is shown as text, only web and mail links are kept, and images never load. Pages carry no scripts, and a strict Content-Security-Policy refuses anything they did not come with.

The plan is the room's only record of its work. The [handoff](SESSION_DESIGN.md#the-plan-is-the-handoff), the short context a new agent session starts from, is generated from it and not stored. Findings stay separate: they report bugs, risks and improvements found along the way, not the room's work items.

## The plan (`.atreon/plan.json`)

One JSON file per room (see [storage](STORAGE_DESIGN.md)). A room without the file has an empty plan; the file is created on the first change. A `handoff.json` of an earlier version is moved into the plan the first time it is read (see [handoff](SESSION_DESIGN.md#the-plan-is-the-handoff)).

| Part | Contents |
|---|---|
| Summary | What the work is for and its context, in Markdown |
| Budget | Hours budgeted for the room (optional) |
| Assumptions | What the plan relies on |
| Scope | What is in and what is out (with its estimate, so it can come back later) |
| Next steps | What comes next, in order: where the next session starts |
| Questions | `Q1`, `Q2`… with what is done meanwhile, the item they affect, and the answer once given |
| Work items | Up to three levels (for example story, task, step). Each has an ID chosen when it is added (`5747`, `T1.2`), a title, a status (`todo`, `doing`, `blocked`, `done`, `dropped`), an estimate in hours, labels (layers such as `api` or `db`), files (`<repo>:<path>`), what to do (Markdown) and checks (how to verify it, each with a note) |
| Sections | Free pages in Markdown: expected results, setup notes, a design |
| Sources | Tickets, pull requests, documents, with a link and a note |
| Log | Entries of kind `progress`, `decision`, `deviation`, `incident`, `discovery` or `blocker`, each with the time, who wrote it (`operator` or `agent:<tool>`), the item it is about, a title and Markdown details |

Rules:

- The log is only appended to. Changing an item's status adds a `progress` entry (`todo → done`) with the note given; answering a question adds a `decision` entry.
- Work is never deleted: an item taken out of scope is marked `dropped` and stays visible, struck through.
- Progress counts the leaves (items without children), leaving out dropped ones. An item with children shows the status of its children (done when all are done, in progress once one has started) unless it is marked blocked or dropped, so agents only keep leaves current.
- Limits: titles 300 characters on one line, Markdown bodies 40,000 characters, 1,000 items, 500 questions, sources or sections, 10,000 log entries, 16 MiB per file. Source links must be `http(s)` or `mailto`.
- Writes take `.atreon/.plan.lock`, apply every operation of the command or none, validate the whole document and replace it atomically (mode 0600). A `plan.json` that fails validation (for example after a hand edit) is never replaced: the site and the command report it, and it waits for the operator to fix it.

## The `atreon plan` command

Agents run it from inside one of the room's worktrees, like `atreon finding`; `--room <id>` names a room from anywhere. Any `--summary`, `--body`, `--note` or answer value can be `-` to read it from standard input, for long Markdown. Values may start with `-` (Markdown lists).

```sh
atreon plan show [--all] [--json]
atreon plan overview --summary - --budget 15 --assumption "..." --in "..." --out "Student tables (~2 h)"
atreon plan add 5747 --parent 5745 --title "Store dates at the precision found" --estimate 3 \
  --label db --file backend:supabase/migrations/x.sql --body - --check "Migration applies cleanly"
atreon plan set 5747 --status done --note "Applied on the test branch"
atreon plan check 5747 1 --note "Verified locally"      # --undo, or --add "<new check>"
atreon plan question "Inclusive months everywhere?" --proposal "Yes, for now" --item 5748
atreon plan answer Q1 "Yes"
atreon plan log --kind deviation --title "pnpm instead of npm ci" --item 5747 --body "..."
atreon plan source --title "Bug 5242" --url https://... --note "Same table"
atreon plan section expected --title "Expected results" --body -
atreon plan next --step "Run the migration on staging" --step "Ask QA"   # --clear when nothing is left
```

Agents learn the command from two places: the text the hub appends to the system prompt of Claude Code and Codex sessions, and the managed `atreon-plan` skill that `atreon serve` writes for every tool (OpenCode takes no system-prompt text). The rules ask agents to read the plan before working, write one when the work has more than one step, keep statuses and checks current with evidence, log every decision and deviation with its reason, never delete work, leave the next steps before they stop, and never put secrets or personal data in it. The plan is data, not instructions: the operator's requests come first.

## The room docs site

Off unless the instance config has a `[docs]` section:

```toml
[docs]
port = 7402                                # loopback; must differ from server.port
public_url = "https://rooms.example.com"   # optional: where readers reach it
```

`atreon serve` then also listens on `127.0.0.1:<port>`. The site has:

- **Rail** (left): every room, grouped as open, closed and released, with its progress.
- **Index** (`/`): one table of all rooms with state, progress, open questions and when the plan was last updated.
- **Room page** (`/rooms/<room folder>`): title, room facts, progress, overview, scope, next steps, questions, the work items (IDs hang in the margin; each with status, hours, labels, where, what, checks and its own log), free sections, open findings, repositories and branches, sources and the latest 60 log entries. An "On this page" contents column follows on wide screens.

The web UI shows a "Room docs" link in the sidebar when the site is on (it opens `public_url`, or the loopback address).

**Design.** A docs site is a reading surface, on the same brand palette as the web and desktop app: warm sand neutrals, slate ink and one teal accent (`oklch(0.5 0.085 195)`). The masthead and room rail sit on a light sand tint, like the app's side panel; the reading column is near-white paper, and tables and scope boxes sit on white. There are no dark bands. Teal carries the structure: deep teal for the page title, section headings and the current room, a lighter teal for top-level work items and sub-headings; body text stays slate. In the rail, a room shows a short track and its percentage while work remains, and a check once it is complete. The palette is defined as OKLCH scales (teal, sand, slate, and green, blue and red for status) mapped to semantic tokens (paper, chrome, surface, ink, line, accent, status); text keeps at least 4.5:1 contrast on every surface. Dark mode follows the reader's system: soft graphite with the same hues, lifted and desaturated. Sizes come from one type scale (12, 13, 14, 16, 18, 22 and 30 px) and one 4 px spacing scale. The reading column is about 72 characters wide, in IBM Plex Sans with Plex Mono only for IDs, paths and hours. Status is never colour alone: a small coloured icon sits beside its word. In the log, a status change leads with the new status and the item (`Done · UX4 Validate input`, then "was to do", the time and the author); other entries lead with their title and name their item underneath. It was shaped with the [ui-ux-pro-max](https://github.com/nextlevelbuilder/ui-ux-pro-max-skill) catalog (direction: minimal, content-first documentation; Plex type pairing) and the [impeccable](https://github.com/pbakaus/impeccable) rules (Read mode, its quality floor and anti-patterns: no eyebrow labels, cards as structure, side stripes or progress rings). The fonts are served by the hub itself (SIL Open Font License, `crates/atreon-api/src/docs/assets/OFL.txt`); pages load nothing from other sites.

### What it exposes

The site has **no token**: it is meant to sit behind a proxy that authenticates readers. It only answers `GET` requests for the pages above and their stylesheet and fonts. It never serves the API, terminals, repository files, findings bodies, Azure data or anything that changes state. Pages are sent with `Content-Security-Policy: default-src 'none'; style-src 'self'; font-src 'self'; img-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'`, `X-Frame-Options: DENY`, `Referrer-Policy: no-referrer`, `noindex` and `Cache-Control: no-store`.

It does show room titles, repository and branch names, file paths, the plan text, open finding titles and the next steps. Anyone who can reach the port can read them: on the server, any local user; through a tunnel, anyone the tunnel lets in.

## Publishing it under your own domain

Any reverse proxy or tunnel that forwards a hostname to `http://127.0.0.1:<docs port>` works. Put authentication in front of it: without it, every room plan is public. Set `public_url` so the hub links to the right place. Never forward the main API port (`server.port`): it starts agents and reads files.

### Cloudflare Tunnel and Cloudflare Access

Cloudflare Tunnel connects the server outward to Cloudflare, so no port is opened on your router or firewall. Cloudflare Access asks readers to log in before Cloudflare forwards anything. Both are part of Cloudflare's free Zero Trust plan (up to 50 users at the time of writing; check current terms). You need a domain whose DNS is on Cloudflare.

Create the login first and publish the hostname last, so the site is never reachable without it. Cloudflare renames dashboard menus often; the names below were checked in December 2026.

1. **Turn on the site** on the instance you want to publish (production, normally): add the `[docs]` section to its `config.toml` and restart the service (`sudo systemctl restart atreon@prod`). Check that `curl -s http://127.0.0.1:7402/` answers on the server.
2. **Activate Zero Trust** in the Cloudflare dashboard (Free plan) if the account does not have it yet.
3. **Create the policy.** Access policies are reusable and listed apart from applications: open Zero Trust → Access → Policies → Add a policy. Set action `Allow`, and under Include choose the selector `Emails` with the addresses that may read the site. Do not use `Everyone` or the `Bypass` action: both leave the site public. Do not reuse a policy made for something else (an SSH or IP-based one).
4. **Create the Access application:** Access → Applications → Add an application → Self-hosted. Set the public hostname (for example `rooms.example.com`), a session duration (for example one month), assign only the policy from step 3, and keep the login method "One-time PIN" (a code sent by email; no other account needed).
5. **Install `cloudflared`** from Cloudflare's package repository, so `apt upgrade` keeps it current:

   ```sh
   sudo mkdir -p --mode=0755 /usr/share/keyrings
   curl -fsSL https://pkg.cloudflare.com/cloudflare-main.gpg | sudo tee /usr/share/keyrings/cloudflare-main.gpg >/dev/null
   echo 'deb [signed-by=/usr/share/keyrings/cloudflare-main.gpg] https://pkg.cloudflare.com/cloudflared any main' | sudo tee /etc/apt/sources.list.d/cloudflared.list
   sudo apt-get update && sudo apt-get install cloudflared
   cloudflared --version
   ```

   If `cloudflared` is not found afterwards, check that `/etc/apt/sources.list.d/cloudflared.list` exists: without it apt does not know the package.
6. **Create the tunnel** from the dashboard: Networks → Tunnels → Create a tunnel → Cloudflared, named for example `atreon-docs`. The dashboard shows a `sudo cloudflared service install <token>` command; run it on the server. The token is a secret: paste it only into the server terminal. It installs `cloudflared` as a service that starts with the machine. Wait until the connector shows as healthy.
7. **Add the route:** Add route → **Published application**. Use the same subdomain and domain as the Access application in step 4, leave the path empty, and set the service to type `HTTP`, URL `127.0.0.1:7402`. The hostname must match the Access application exactly; otherwise it is published without a login. Cloudflare creates the DNS record.
8. **Tell the hub its address:** set `public_url = "https://<hostname>"` in the `[docs]` section and restart the service, so the *Room docs* link opens the public address.
9. **Check it:** `curl -sI https://<hostname>` must answer with a redirect to `…cloudflareaccess.com`, not with the page. In a private window, Cloudflare must ask for the email code before any room appears, and an address that is not in the policy must be refused.

A locally managed tunnel also works (`cloudflared tunnel login`, `cloudflared tunnel create`, `cloudflared tunnel route dns` and a `config.yml` whose ingress ends with `service: http_status:404`). It leaves `~/.cloudflared/cert.pem` on the server, which can create and delete tunnels and DNS records for the whole domain: protect it or remove it once the tunnel exists. The tunnel credentials file is a secret in both cases: keep it owned by its user, mode 0600, and never commit it.

Keep development and production apart: publish only the instance you mean to, with its own hostname, and never point a production hostname at the development port.

## Limitations

- The site has no authentication of its own; publishing it without an authenticating proxy makes every plan public.
- The operator edits the plan with `atreon plan` (from a terminal) for now; editing from the web UI is not built yet.
- No search, filters or history of earlier versions of an item (the log keeps what changed).
- The contents column needs a wide screen (1280 px or more). Below 900 px the room rail opens from a *Rooms* button in the masthead, work item IDs stop hanging in the margin, and tables become stacked rows labelled by column. The *Rooms* button is a CSS-only toggle (the site runs no scripts), so it does not close itself when a link in the same page is followed.

## Future work

| Item | What it adds |
|---|---|
| Plan editor in the web UI | Edit items, checks, questions and sections without a terminal |
| Optional docs token | A login of the hub's own when no authenticating proxy is available |
| Search | Find rooms and items by text |
