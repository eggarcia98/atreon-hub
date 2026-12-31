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

Open **Settings → Atreon instructions**, choose a tab and select **Edit instructions**. Use **Write** to edit the Markdown and **Preview** to check the headings and commands. **Save instructions** applies your changes to the selected tab. When you close the editor with unsaved changes, you can keep the draft in Settings and use **Resume editing** to continue. Leaving Settings clears unsaved drafts. To return to the current built-in text, choose **Restore default**, review the draft and save it. Saved custom text stays in place through updates until you restore the default.

- **Claude Code & Codex** edits the launch instructions. The *Atreon instructions* checkbox is on by default. For future starts and resumes in ordinary rooms, Atreon fills in `{room}` with the room folder name, `{repositories}` with the repository list and `{atreon}` with the command’s absolute path. Running sessions keep their current text. Pre-rooms use separate instructions.
- **OpenCode** edits the shared `atreon-plan` skill. Claude Code and Codex can also load this skill, even with *Atreon instructions* off. Saving updates both managed copies immediately. The hub reapplies your saved text at startup and replaces `{atreon}` with the current command path at each install. The built-in skill gets the room ID from `atreon plan show` and lists the room’s repositories with `atreon scripts show`. Keep the OpenCode scripts check to continue receiving script review requests.

Both defaults explain the room plan, how to record a finding on request, how to keep development servers on loopback and which port to forward. They also tell agents to omit `Co-Authored-By` trailers from commits.

**Scripts.** Agents also record each repository's main commands, usually run, dev and tests, for the **Scripts** tab. The sheet belongs to the repository, so every room sees it. The hub asks for a review only when there is no sheet, or when it is from an earlier day and a file that defines scripts (`package.json`, `Cargo.toml`, `Makefile` and similar) has changed. Changes count once staged or committed, and days follow the server's time zone. Claude Code and Codex get this request after the room instructions at launch, only when a review is due, and only with *Atreon instructions* on. OpenCode checks with `atreon scripts status`.

You can also ask an agent directly. The explorer's *Ask the agent* tab has ready-made requests to copy, such as "update the room plan", "record a finding" or review the scripts.

## Skills

The Agents page also lists the global **skills** each agent can see. You can add, edit and delete them there:

- A skill for Claude Code goes to `~/.claude/skills/`.
- A skill for Codex goes to `~/.agents/skills/`.
- OpenCode reads both folders.

The hub keeps two skills of its own:

- `atreon-plan` always;
- `atreon-azure` when Azure DevOps is connected.

The hub marks these skills as its own and rewrites them when it needs to. It never replaces a skill you wrote, even one with the same name.

## Orchestrators and subagents

The Agents page's **Subagents** tab sets up, per agent, an orchestrator and the subagents it may delegate to. The goal is a lighter main conversation: simple tasks stay there, and only heavy or risky work goes to a subagent, which reports back in a few lines.

**Orchestrator.** These are the standing instructions the main conversation always reads. They say when to work alone and when to delegate. The switch turns them on or off, and **Edit** changes the text (*Use the suggested text* restores the hub's).

| Agent | Where the hub writes it |
|---|---|
| Claude Code | `~/.claude/rules/atreon-orchestrator.md`, a file of its own |
| Codex | A marked block in `~/.codex/AGENTS.md` |
| OpenCode | A marked block in `~/.config/opencode/AGENTS.md` |

Text outside the block is never changed. A file the hub did not write is never replaced. Turning the orchestrator off removes only the hub's file or block and keeps its text for later.

**Subagents.** Each is one file in the agent's folder: `~/.claude/agents/<name>.md`, `~/.codex/agents/<name>.toml` or `~/.config/opencode/agents/<name>.md`. You can add, edit, turn off and delete them, and set a model and reasoning effort for each.

- Turning a subagent off moves its file, unchanged, to the instance's `data/agents/disabled/<agent>/`, where no agent reads it. Turning it on moves it back.
- Editing keeps the file's other fields.
- A subagent with the same name is never replaced.

**Defaults.** On first start, each agent gets three subagents and its orchestrator turned on. A deleted default does not come back; use **Restore defaults** to add the missing ones.

| Subagent | Role | Claude Code | Codex | OpenCode |
|---|---|---|---|---|
| `planner` | Plans ambiguous or wide changes; changes no code | Claude Opus 5.6 (`claude-opus-5-6`), high | GPT-6.3 Astra (`gpt-6.3-astra`), medium | SubQ Savant 1.4 Free (`opencode/subq-savant-1.4-free`) |
| `implementer` | Makes a planned, large change and tests it | Claude Sonnet 5.6 (`claude-sonnet-5-6`), medium | GPT-6.2 Sol (`gpt-6.2-sol`), low | Muse Ember 1.1 Free (`opencode/muse-ember-1.1-free`) |
| `verifier` | Reviews a risky change independently; changes no code | Claude Opus 5.6 (`claude-opus-5-6`), high | GPT-6.3 Astra (`gpt-6.3-astra`), medium | SubQ Savant 1.4 Free (`opencode/subq-savant-1.4-free`) |

Each default has a color, shown as a dot next to its name: planner blue, implementer green and verifier purple. Claude Code gets the color name (`color: "blue"`) and OpenCode a hex value (`color: "#3B82F6"`). Codex agent files take no color, and Codex drops a file that has one, so Codex subagents have none. Editing a subagent keeps its color.

Each subagent uses one model version, chosen by name from the list. A subagent file that holds a Claude Code alias (`opus`, `sonnet`, `haiku`, `fable`) is shown as today's version of it, and saving writes that version. When a new version comes out, edit the subagent to use it. Which models you can use depends on your account and plan.

**One level only.** Subagents cannot start subagents of their own. Sessions launched by the hub enforce this:

- Claude Code: `CLAUDE_CODE_MAX_SUBAGENT_SPAWN_DEPTH=1`;
- Codex: `-c agents.max_depth=1`;
- OpenCode: its default depth of 1.

The default subagents also have that tool removed (`disallowedTools: Agent` for Claude Code, `permission: task: deny` for OpenCode).

**Planner and verifier cannot edit files.** Claude Code's get `disallowedTools: Agent, Edit, Write, NotebookEdit`, and OpenCode's `edit: deny`. They keep shell commands, to explore and run checks; their instructions forbid changing files through the shell too. Codex has no confirmed way to restrict one agent, so its planner and verifier rely on their instructions. Editing a subagent in the page keeps these lines; remove them from the file to lift the restriction.

## Limitations

- OpenCode works in one worktree at a time.
- Only files directly in each subagent folder are listed. Claude Code also reads subfolders, and OpenCode also reads `~/.config/opencode/agent/`.
- Codex reads `~/.codex/AGENTS.override.md` instead of `AGENTS.md` when it exists, and then ignores the orchestrator. The page warns about this.
- While `~/.config/opencode/AGENTS.md` exists, OpenCode stops reading `~/.claude/CLAUDE.md` as its global rules.
- Editing a Codex subagent rewrites its TOML file, so comments in it are lost.
- The limit of one subagent level applies to sessions the hub launches. Other sessions follow each agent's own settings.
- Agent processes run as the instance's user and can read that user's files. Use each agent's own permission settings to limit what it does.
- Conversation titles shown in the room window come from each agent's own files. They are display only.
