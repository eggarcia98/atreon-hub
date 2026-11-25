# AI Session Manager

Documentation for the MVP of AI Session Manager, which manages Ubuntu-hosted AI coding sessions (Claude Code, Codex, OpenCode) from a Mac. A task groups one or more real Git worktrees, private findings and reusable handoff context. The Ubuntu server owns agent processes; closing the Mac client does not stop them.

The MVP is built **functionality first**: a working UI ↔ server loop comes before security hardening. Each design document ends with a **Future hardening** section listing planned reinforcements that are intentionally not part of the first version.

**Approval gate:** Do not scaffold, install dependencies, run agents or implement the product until the owner explicitly approves implementation, phase by phase.

## Review in this order

| Document | What it answers |
|---|---|
| [AGENTS.md](AGENTS.md) | What contributors and coding agents may do now |
| [Project spec](docs/PROJECT_SPEC.md) | What the MVP does, its trust model and how to accept it |
| [Architecture](docs/ARCHITECTURE.md) | Components, process model and connection security |
| [Storage design](docs/STORAGE_DESIGN.md) | Which paths and records own which data, and how findings are created |
| [Session design](docs/SESSION_DESIGN.md) | Provisioning, runs, terminal reconnect, task states and release |
| [Agent adapters](docs/AGENT_ADAPTERS.md) | Anchor selection and per-tool launch behavior |
| [Installation and deployment](docs/INSTALLATION_AND_DEPLOYMENT.md) | Source checkout, development and production instances |
| [Implementation plan](docs/IMPLEMENTATION_PLAN.md) | Repository layout and phases with acceptance criteria |
| [Decisions and open questions](docs/OPEN_QUESTIONS.md) | What is settled and what still needs validation |

Read the project spec first. Treat open questions as unresolved rather than permission to expand scope.
