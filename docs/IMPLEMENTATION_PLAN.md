# Deliver the MVP in verifiable slices

**Blocked on explicit implementation approval.** These are future work items, not completed tests or authorization to build.

| Slice | Deliverable | Exit evidence |
|---|---|---|
| 0. Instance foundation | Explicit instance configuration, isolated service identities and roots, fixture setup, startup validation | Concurrent fixture instances; reject overlap, shared Git state and unauthorized access; no production dependencies |
| 1. Catalog and workspace | SQLite schema and operation journal; repository registration; single- and N-repo provisioning, close and release | Temp Git repositories prove paths and registration; inject a failure on repo 2 and verify safe recovery; reject collisions, symlink parents, dirty worktrees and unpreserved changes |
| 2. Runtime and replay | Ubuntu service, process ownership, durable run journal and output, stop and reconnect | A short-lived test process runs independently of the client; reconnect has no stream gaps or duplicate launch; API restart preserves an owned run; runtime loss never triggers automatic rerun |
| 3. Native tools | Claude Code, Codex and OpenCode adapters | On Ubuntu with documented versions, verify auth preflight, actual cwd, cross-repo access boundaries, exact-ID resume or explicit unavailability; never run agent acceptance tests against production repos |
| 4. Private context | Task-local findings and versioned handoff | Validate IDs/enums and repo membership; edits preserve IDs; release preserves records; fresh session uses reviewed context only |
| 5. Mac client and connectivity | Svelte 5/Vite UI, Tauri 2 desktop shell and loopback browser route, documented SSH/Tailscale flow | Exercise task creation, launch, disconnect/replay, findings and release end to end; verify auth, loopback-only binding, port conflict behavior, and remote service reachability |

Add a final packaging slice for the local installer, service configuration, safe upgrade/backup/restore and uninstall tests, covering MVP-09 and MVP-10. GitHub release automation is deferred. See [installation and deployment](INSTALLATION_AND_DEPLOYMENT.md).

Prefer state-machine and adapter contract tests before platform smoke tests. Use disposable repositories and a non-AI test process for routine CI. Keep live-provider smoke tests opt-in. Exercise abrupt failure at each boundary between a durable intent and an external side effect. Run an end-to-end demo for each supported adapter and trace the results back to [MVP acceptance criteria](PROJECT_SPEC.md).

Start with manual SSH forwarding rather than automated tunnel management. It keeps the first connectivity path inspectable; desktop helpers can follow after the core reconnect flow works.
