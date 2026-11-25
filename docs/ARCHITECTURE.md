# Ubuntu owns execution; the Mac can disconnect

The backend is Rust with Axum for the API and Tokio for asynchronous I/O and supervision. The hybrid client is a Svelte 5 / Vite frontend in a Tauri 2 Mac shell. Keep the UI portable across the desktop shell and a browser served through a trusted loopback endpoint; desktop-only helpers are optional enhancements, not prerequisites for core workflows.

## Responsibilities

| Component | Owns | Does not own |
|---|---|---|
| Mac client | Task UI, output rendering, reconnect cursor, user intent, optional local tunnel controls | Ubuntu paths, agent credentials, authoritative lifecycle |
| Axum API | Authentication, validation, queries, authorized mutations, replay/live stream | Terminal lifetime or provider decisions |
| Durable Ubuntu runtime | Run ownership, terminal/streams, process-group control, durable output and exit evidence | Automatic model calls or policy bypasses |
| Workspace and storage services | Git worktrees, SQLite, task-private files, operation reconciliation | Agent-authored state transitions |
| Native adapters | Capability checks, validated launch context, native session identity when available | Task allocation, Git cleanup, product status |

The API and runtime are logical boundaries. Run the supervisor as an Ubuntu service independent of the Mac, SSH tunnel, browser connections, and API request lifetime. If the API restarts while the supervisor survives, reconnect to the supervisor and reconcile durable state. If the supervisor disappears, recover only from verifiable live ownership or exit evidence. Do not treat a stored PID as proof; see [session design](SESSION_DESIGN.md).

## Connection and trust

- Bind the manager API to Ubuntu loopback. Authenticate API calls and streams, including through tunnels. For browser access, enforce an explicit origin policy and protect state-changing requests from cross-site requests. Restrict the Tauri bridge to intended operations and trusted origins.
- Run the manager and native tools without root, under a dedicated Ubuntu identity per instance. Keep provider credentials on Ubuntu, out of the API payloads, logs, and handoff. Never transmit Mac credentials to an agent.
- Use fixed executable resolution, explicit argument vectors, a controlled environment, and validated working directories. Never interpolate task names, refs, paths, or prompts into shell commands. Use native tool approval controls; repository isolation through Git is **not** a security sandbox.
- The first release assumes trusted repositories and one operator. Repository content, terminal escapes, and agent output are still untrusted inputs. Sanitize terminal rendering, restrict access to logs, and do not expose the managed root as a general file server.

## Port forwarding

Use an SSH local forward from the Mac. For example, assuming the manager listens on Ubuntu loopback production port 7400 and a dev server on 3000:

```sh
ssh -N -o ExitOnForwardFailure=yes \
  -L 127.0.0.1:17400:127.0.0.1:7400 \
  -L 127.0.0.1:13000:127.0.0.1:3000 user@ubuntu-host
```

Open the manager on Mac loopback port 17400 and the dev service on 13000. On a tailnet, replace `ubuntu-host` with its Tailscale address or DNS name and use an authorized SSH connection. Tailscale is an alternative network path, not a reason to bind either service publicly. Verify the SSH host identity; do not bypass host-key checking. Detect local port conflicts and report tunnel failure; separately check the remote service, since a successful forward setup does not prove that the service is listening. Persist only forwarding definitions and task association; derive live availability rather than trusting old connection state. No automatic firewall changes or public sharing.

See [OpenSSH local forwarding](https://man.openbsd.org/ssh#L) and [Tailscale SSH](https://tailscale.com/kb/1193/tailscale-ssh).

## Deployment boundary

The source checkout is separate from both managed roots. Production and development use distinct Linux identities, configurations, ports, sockets, databases, Git stores and native agent state. See [installation and deployment](INSTALLATION_AND_DEPLOYMENT.md) for the mandatory isolation and installer contract.
