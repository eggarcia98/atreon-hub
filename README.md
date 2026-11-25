# AI Session Manager — Starter Pack

A documentation-only MVP for managing AI coding sessions on Ubuntu from a Mac. A task groups one or more real Git worktrees, private findings, and reusable handoff context. The Ubuntu runtime owns agent processes; closing the Mac client does not stop them.

**Approval gate:** This pack is for review. Do not scaffold, install dependencies, run agents, or implement the product until the owner explicitly approves implementation.

## Review in this order

| Document | What it answers |
|---|---|
| [AGENTS.md](AGENTS.md) | What contributors and coding agents may do now |
| [Project spec](docs/PROJECT_SPEC.md) | What the MVP does and how to accept it |
| [Architecture](docs/ARCHITECTURE.md) | Where responsibilities and trust boundaries sit |
| [Storage design](docs/STORAGE_DESIGN.md) | Which paths and records own which data |
| [Session design](docs/SESSION_DESIGN.md) | What happens on start, disconnect, resume, and cleanup |
| [Agent adapters](docs/AGENT_ADAPTERS.md) | Which behaviors depend on the native tool |
| [Implementation plan](docs/IMPLEMENTATION_PLAN.md) | What to build and test after approval |
| [Installation and deployment](docs/INSTALLATION_AND_DEPLOYMENT.md) | Source checkout, installer, and isolated production/development instances |
| [Open questions](docs/OPEN_QUESTIONS.md) | What still needs validation or a decision |

Read the project spec first. Treat open questions as unresolved rather than permission to expand scope.
