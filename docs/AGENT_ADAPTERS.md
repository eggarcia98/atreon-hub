# Native adapters with explicit working directories

Launch installed tools on Ubuntu under the runtime identity. The manager does not replace native tools with model APIs or emulate their resume behavior. Inspect the selected binary, version, native auth readiness, and capability matrix before enabling launch or resume.

## Proposed MVP launch policy to validate

| Adapter | Single-repo Task | Multi-repo Task |
|---|---|---|
| Claude Code | Start in selected task worktree. | Start in the task root, with explicit access limited to selected worktrees where supported. Validate repository guidance discovery individually. |
| Codex | Start in selected task worktree; use the supported working-directory mechanism if needed. | Start in a selected primary task worktree and explicitly grant only the remaining selected worktrees where supported; do not assume the non-Git task root is equivalent. |
| OpenCode | Start in or explicitly target the selected task worktree. | Use a selected primary task worktree; enable cross-repo access only after validating the supported workspace and permission behavior. If cross-repo access cannot be verified, mark multi-repo launch unavailable; separate single-worktree sessions within the task require explicit operator selection. |

“Primary task worktree” means the operator-selected anchor under `tasks/task-{id}/`, never the primary checkout under `repositories/`. A multi-repo task always exists independently of whether a given adapter supports a single session across all its worktrees. If exact native permissions or cwd cannot be enforced for a requested mode, mark the mode unavailable; never widen access or silently fall back. Directory selection does not itself enforce a sandbox.

## Common adapter contract

- Preflight returns supported launch scopes, effective cwd, explicit additional worktree paths, auth readiness, and exact-ID resume capability.
- Launch builds a trusted executable and argument vector plus a controlled environment; the supervisor owns I/O and process lifecycle. Give interactive tools the appropriate PTY and preserve native confirmation prompts.
- Capture a stable native conversation ID only from a supported interface or verifiable provider record. Store it as opaque alongside manager session ID, tool/version, Ubuntu user, scope and cwd. Do not scrape arbitrary terminal text and assume a match.
- Resume targets that exact native ID. Disable it for missing records, mismatched roots or identity, unsupported versions, or unverified capability. Do not select the provider's “latest” session as a substitute. Offer reviewed handoff and explicit fresh start instead.
- Map adapter failures to actionable status (missing binary, auth required, scope unsupported, missing session, runtime failure). Do not automate approval prompts, retries that could duplicate work, or switching providers.

Before supporting an installed version, exercise start, attach, stop, restart reconciliation, and exact-ID resume or explicit unavailability. Refer to the [Claude Code CLI reference](https://code.claude.com/docs/en/cli-reference), [Codex developer commands](https://learn.chatgpt.com/docs/developer-commands?surface=cli), and [OpenCode CLI reference](https://opencode.ai/docs/cli/). This is an integration design, not a tested adapter compatibility claim.

Native state and credentials must be isolated by execution context; see [instance isolation](INSTALLATION_AND_DEPLOYMENT.md). Never resume a session from another instance.
