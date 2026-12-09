# Agents

Atreon Hub runs the agents' own command-line tools on the server, as the instance's user. Each agent uses its own sign-in, settings and approval prompts. Atreon never answers a prompt for you or widens what an agent may do.

## Supported agents

| | Claude Code | Codex | OpenCode |
|---|---|---|---|
| Tested versions | 2.1.x | 0.172.x | 1.19.x |
| Uses the room's other worktrees | Yes | Yes | No, only its own |
| Resume a conversation | Yes | Yes, once it has been used | Yes, once it has been used |
| Start from a handoff | New or resumed session | New session | New session |
| Receives Atreon's instructions at launch | Yes | Yes | Through the `atreon-plan` skill |

Codex and OpenCode cannot be given a conversation ID when they start. The hub links the conversation after your first message, so a session that was never used cannot be resumed.

A newer version still launches, with an *untested version* warning.

## Install and sign in

The **Agents** page shows each agent's version and whether it is signed in.

- **Install** downloads the vendor's official installer over HTTPS and runs it as the service user, without root. The installer itself is not checksummed, because vendors do not publish checksums.
- **Sign in** runs the agent's own login in a terminal:

| Agent | Sign-in |
|---|---|
| Claude Code | `claude auth login`: open the link, paste the code back |
| Codex | `codex login --device-auth`: enter the code shown in your browser |
| OpenCode | `opencode auth login`: pick a provider, then sign in to it |

The hub never reads, copies or stores agent credentials. You can also sign in from a shell on the server as the service user.

## Choosing where an agent starts

An agent starts in one of the room's worktrees, its **anchor**.

- In a one-repository room, the anchor is that worktree.
- With several repositories, you pick the anchor. By default it is the repository labeled *frontend*, otherwise the first one alphabetically.

**Access** controls what else the agent can use:

- **Room** (the default) also grants the other worktrees.
- **Anchor only** keeps the agent in its own folder.

For OpenCode, which cannot be granted other folders, you can instead describe the other repositories in its first message.

## What Atreon tells the agent

With *Atreon instructions* on (the default), Claude Code and Codex receive a short note at launch. It covers the room's repositories, how to keep the room plan, and how to record a finding. OpenCode learns the same through the `atreon-plan` skill.

You can also ask an agent directly. The explorer's *Ask the agent* sheet has ready-made requests to copy, such as "update the room plan" or "record a finding".

## Skills

The Agents page also lists the global **skills** each agent can see. You can add, edit and delete them there:

- A skill for Claude Code goes to `~/.claude/skills/`.
- A skill for Codex goes to `~/.agents/skills/`.
- OpenCode reads both folders.

The hub keeps two skills of its own:

- `atreon-plan` always;
- `atreon-azure` when Azure DevOps is connected.

The hub marks these skills as its own and rewrites them when it needs to. It never replaces a skill you wrote, even one with the same name.

## Limitations

- OpenCode works in one worktree at a time.
- Agent processes run as the instance's user and can read that user's files. Use each agent's own permission settings to limit what it does.
- Conversation titles shown in the room window come from each agent's own files. They are display only.
