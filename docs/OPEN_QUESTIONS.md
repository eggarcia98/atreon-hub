# Resolve integration details without reopening MVP scope

The stack, directory layout, task-local findings, three native adapters and implementation approval gate are settled. These questions refine how to implement them.

| Question | Baseline until resolved | Resolve before |
|---|---|---|
| Which exact native state overrides and service authentication flows are supported? | Separate Linux identities and homes; fail closed if isolation cannot be verified. | Enabling each adapter |
| Which versions and native capabilities are supportable? | Do not promise exact-ID resume or multi-repo access for an unverified version or mode. Validate actual cwd, instructions discovery and access boundaries for each adapter. | Enabling that adapter mode |
| How does the runtime prove live identity across API restart? | Independent Ubuntu supervisor; unverified runs block conflicting actions instead of being restarted or signaled. | Runtime implementation |
| What output limits, retention and backup policy are acceptable? | Keep history on close/release; no implicit purge; warn if output cannot be persisted. Include Git and task artifacts in a tested restore plan. | End-to-end release |
| Which Mac authentication and tunnel UX ships first? | Explicit authenticated loopback connection and manual SSH forwarding; tailnet use does not remove API auth. | Client deployment |
| What proof counts as preserving commits before release? | Keep branch refs; until an explicit preservation policy is accepted, block if safe retention cannot be established. | Enabling release |

## Explicitly deferred

Repository-global findings and cross-task aggregation; ticket promotion, creation, or synchronization; automatic model coordination; portable native session migration. Preserve stable finding IDs and provenance without prebuilding any of these features.

## Approval

Review the scope and invariants in [Project spec](PROJECT_SPEC.md). Approve implementation explicitly before any scaffolding or execution work.
