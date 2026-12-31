// Typed client for the Atreon Hub HTTP API (/api/v1).
// The bearer token lives in localStorage, which browsers separate per
// origin (scheme, host and port), so each instance profile keeps its own.

export type Instance = {
  name: string;
  id: string;
  version: string;
  /** Where the read-only room docs site is reached, when it is on. */
  docs_url: string | null;
};

/** Instance settings changed from the UI (`data/settings.json` on the server). */
export type Settings = {
  /** Where the Room docs link points instead of the config's address. */
  docs_url: string | null;
  /** The address from the instance config's `[docs]` section, if the site is on. */
  docs_default_url: string | null;
  /** Show each room's running session under it in the sidebar. */
  show_sessions: boolean;
  agent_instructions?: string;
  default_instructions: string;
  plan_skill?: string;
  default_plan_skill: string;
  max_instruction_bytes: number;
};

/** A branch a room could continue: local, on `origin`, or both. */
export type Branch = {
  name: string;
  local: boolean;
  remote: boolean;
  /** Checked out in a worktree, so a room cannot take it. */
  in_use: boolean;
};

export type Repository = {
  id: string;
  remote_url: string;
  is_frontend: boolean;
  state: 'cloning' | 'ready' | 'clone_failed';
  last_error: string | null;
  created_at: string;
  /** A user-selected branch, or null to follow the clone's origin/HEAD. */
  preferred_base?: string | null;
  /** Effective starting point for new rooms. */
  default_base: string | null;
};

export type RoomState = 'provisioning' | 'ready' | 'closed' | 'released' | 'provision_failed';

export type Member = {
  repo_id: string;
  base_ref: string;
  base_commit: string;
  /** `null` in a pre-room: the worktree is detached at `base_commit`. */
  branch: string | null;
  state: 'pending' | 'created' | 'removing' | 'removed';
  path: string;
};

export const ROOM_KINDS = ['feature', 'bug', 'task', 'hotfix'] as const;
export type RoomKind = (typeof ROOM_KINDS)[number];

/** Default branch prefix per room kind (mirrors `RoomKind::branch_prefix`). */
export const BRANCH_PREFIX: Record<RoomKind, string> = {
  feature: 'feat',
  bug: 'fix',
  task: 'chore',
  hotfix: 'hotfix',
};

export type Room = {
  id: number;
  title: string;
  /** Folder name; the room's docs page is `<docs_url>/rooms/<dir>`. */
  dir: string;
  kind: RoomKind;
  /** A pre-room: short-lived, no branch, no plan, not on the docs site. */
  pre_room: boolean;
  state: RoomState;
  last_error: string | null;
  created_at: string;
  updated_at: string;
  members: Member[];
  /** The unfinished agent run, if any. */
  active_run: string | null;
  /** The unfinished console (manual shell beside the agent), if any. */
  active_console: string | null;
  /** State of the newest agent run; `null` before the first session. */
  last_run_state: RunState | null;
  /** A pre-room's proposal, once its agent wrote one. Agent text: show as text. */
  proposal?: Proposal | null;
  /** Why a pre-room's proposal file could not be read. */
  proposal_error?: string | null;
};

export type Verdict = 'worth' | 'not_worth' | 'unsure';

/** A room a pre-room's agent suggests opening. */
export type ProposedRoom = {
  title: string;
  kind: RoomKind;
  /** The kind's default branch when absent. */
  branch?: string | null;
  /** The repository's default base when `base_ref` is absent. */
  repositories: { repo_id: string; base_ref?: string | null }[];
  /** Finding IDs, of any room, the room should take on. */
  findings: string[];
  notes: string;
};

/** A pre-room agent's verdict on the idea and the rooms it suggests. */
export type Proposal = {
  version: number;
  room: number;
  updated_at: string;
  updated_by: string | null;
  verdict: Verdict | null;
  summary: string;
  rooms: ProposedRoom[];
};

/** What discarding a pre-room deletes, or why it cannot yet. */
export type DiscardPlan = {
  room_id: number;
  title: string;
  /** Blocked for a reason other than running sessions. */
  blocked: boolean;
  blockers: string[];
  /** The agent run or console is running; discarding stops it first. */
  active_runs: boolean;
  worktrees: { repo_id: string; path: string; losses: string[]; ignored: string[] }[];
};

export type RunState = 'starting' | 'running' | 'succeeded' | 'failed' | 'stopped' | 'interrupted';

export type ChangeKind =
  | 'modified'
  | 'added'
  | 'deleted'
  | 'renamed'
  | 'copied'
  | 'type_changed'
  | 'untracked'
  | 'conflict';

export type ChangedFile = {
  /** Relative to the worktree. */
  path: string;
  orig_path: string | null;
  kind: ChangeKind;
  /** Accepted (in the index). */
  staged: boolean;
  /** Not yet accepted. */
  unstaged: boolean;
  added: number | null;
  removed: number | null;
};

export type ChangeScope = 'uncommitted' | 'branch';

/** A room worktree's changes, from Git. */
export type RepoChanges = {
  repo_id: string;
  path: string;
  branch: string | null;
  head: string | null;
  base: string;
  merge_base: string | null;
  ahead: number;
  behind: number;
  operation: 'merge' | 'rebase' | 'cherry-pick' | 'revert' | null;
  uncommitted: ChangedFile[];
  branch_files: ChangedFile[];
  truncated: boolean;
};

/** The earlier version of a changed file. */
export type Original =
  | { kind: 'absent' }
  | { kind: 'text'; content: string }
  | { kind: 'binary'; size: number }
  | { kind: 'too_large'; size: number };

export interface RepoScript {
  command: string;
  /** The framework or runtime it works on, such as `nextjs`. */
  engine: string;
  description: string;
}

/** The script sheet of one repository of a room, written by agents. */
export interface RepoScripts {
  repository: string;
  /** `null` while no agent has reviewed the repository. */
  updated_at: string | null;
  updated_by: string | null;
  scripts: RepoScript[];
  /** Why the stored sheet can't be read. */
  error: string | null;
}

/** A TCP port a room's process listens on, on the server. */
export type RoomPort = {
  port: number;
  /** `127.0.0.1`, `0.0.0.0`, `::1`, `::` or another server address. */
  address: string;
  pid: number;
  process: string;
  command: string;
};

export type Run = {
  id: string;
  session_id: string;
  room_id: number;
  state: RunState;
  program: string;
  cwd: string;
  exit_code: number | null;
  exit_signal: number | null;
  error: string | null;
  log_truncated: boolean;
  started_at: string;
  ended_at: string | null;
  tool_version: string | null;
  /** The session's tool, where a single run is returned. */
  tool?: string | null;
  /** 1 when the run started its session, 2+ when it continued it. */
  session_run?: number | null;
  /** A console: the manual shell beside the agent. */
  console: boolean;
};

/** From terminal timing only: output now, output since your last input, or neither. */
export type Activity = 'working' | 'waiting' | 'idle';

export type RunAttention = { activity: Activity; bells: number };

export type PullRequest = {
  repo_id: string;
  branch: string;
  number: number;
  state: 'open' | 'draft' | 'merged' | 'closed';
  url: string;
  title: string;
};

export type PullRequests = {
  available: boolean;
  problem: string | null;
  /** By room ID. */
  rooms: Record<string, PullRequest[]>;
};

export type Tool = {
  name: string;
  available: boolean;
  program: string | null;
  version: string | null;
  tested: boolean;
  credentials_found: boolean | null;
  supports_resume: boolean;
  supports_extra_dirs: boolean;
  supports_initial_prompt: boolean;
  supports_system_prompt: boolean;
  problem: string | null;
};

/** A folder where agents look for global skills. */
export type SkillRoot = { path: string; tools: string[]; exists: boolean };

/** One skill name, every folder it is in, and the agents that see it. */
export type Skill = {
  name: string;
  description: string | null;
  locations: string[];
  tools: string[];
  problems: string[];
};

export type Skills = { roots: SkillRoot[]; skills: Skill[] };

/** A skill opened for editing, with every copy of it. */
export type SkillDetail = {
  name: string;
  description: string;
  body: string;
  copies: { location: string; tools: string[]; read_only: boolean; has_other_files: boolean }[];
  copies_differ: boolean;
  version: string;
};

/** An agent's sign-in terminal; attach to `run` like any run. */
export type SignIn = { tool: string; run: string; running: boolean; exit_code: number | null };

/** The native command each agent's sign-in runs, as shown to the operator. */
export const SIGN_IN_COMMANDS: Record<string, string> = {
  'claude-code': 'claude auth login',
  codex: 'codex login --device-auth',
  opencode: 'opencode auth login',
};

/**
 * Each agent's official installer: the script the server downloads and runs
 * for the service user, and where the command ends up. Kept in step with
 * crates/atreon-adapters/src/install.rs.
 */
export const INSTALLERS: Record<string, { url: string; target: string }> = {
  'claude-code': { url: 'https://claude.ai/install.sh', target: '~/.local/bin/claude' },
  codex: { url: 'https://chatgpt.com/codex/install.sh', target: '~/.local/bin/codex' },
  opencode: { url: 'https://opencode.ai/install', target: '~/.opencode/bin/opencode' },
};

/** A subagent file of one agent, on or off. */
export type Subagent = {
  name: string;
  description: string | null;
  model: string | null;
  effort: string | null;
  /** A Claude Code color name or an OpenCode hex value, as in the file. */
  color: string | null;
  /** Off: the file is kept by the hub where no agent reads it. */
  enabled: boolean;
  /** Installed by the hub as one of its defaults. */
  default: boolean;
  location: string;
  /** A link or an unreadable file: shown, never changed. */
  read_only: boolean;
  problems: string[];
};

/** A subagent opened for editing. */
export type SubagentDetail = Subagent & { instructions: string; version: string };

/** The main conversation's instructions for one agent. */
export type Orchestrator = {
  enabled: boolean;
  /** The hub's file or block is on disk. */
  installed: boolean;
  location: string;
  instructions: string;
  /** The text is the hub's suggestion. */
  default_text: boolean;
  problems: string[];
};

/** One agent's orchestrator and subagents. */
export type AgentConfig = {
  tool: string;
  agents_dir: string;
  /** Effort values accepted; empty when the agent takes a free-form variant. */
  efforts: string[];
  orchestrator: Orchestrator;
  subagents: Subagent[];
};

export type AgentsConfig = {
  agents: AgentConfig[];
  default_orchestrators: Record<string, string>;
};

/** What the operator writes for a subagent. */
export type SubagentInput = {
  description: string;
  model: string;
  effort: string;
  instructions: string;
};

/** Skill directories written and removed by a save or delete. */
export type SkillChange = { written: string[]; removed: string[] };

/** The native agents, in display order (the shell is not an agent). */
export const AGENTS = ['claude-code', 'codex', 'opencode'] as const;
export const AGENT_LABELS: Record<string, string> = {
  'claude-code': 'Claude Code',
  codex: 'Codex',
  opencode: 'OpenCode',
  shell: 'Shell',
};

export type SessionScope = 'room' | 'anchor';

export type Session = {
  id: string;
  tool: string;
  anchor_repo: string;
  scope: SessionScope;
  native_session_id: string | null;
  created_at: string;
  runs: number;
  last_run: Run | null;
};

export const FINDING_TYPES = ['bug', 'security', 'performance', 'refactor', 'improvement'] as const;
export const SEVERITIES = ['low', 'medium', 'high', 'critical'] as const;
export const FINDING_STATUSES = ['open', 'acknowledged', 'resolved', 'dismissed'] as const;

export type FindingType = (typeof FINDING_TYPES)[number];
export type Severity = (typeof SEVERITIES)[number];
export type FindingStatus = (typeof FINDING_STATUSES)[number];

export type Finding = {
  id: string;
  repository: string;
  type: FindingType;
  severity: Severity;
  status: FindingStatus;
  origin: 'operator' | 'agent';
  created_at: string;
  title: string;
  description: string;
  location: string | null;
  action: string | null;
  file: string;
};

export type Findings = {
  findings: Finding[];
  /** Files that failed validation; shown, never hidden or deleted. */
  invalid: { file: string; error: string }[];
};

export type NewFinding = {
  repository: string;
  type: FindingType;
  severity: Severity;
  title: string;
  description: string;
  location: string | null;
  action: string | null;
};

export type HandoffPreview = {
  tool: string;
  anchor: string;
  scope: SessionScope;
  /** Set when the handoff goes into this existing session. */
  resume_session: string | null;
  describe_repositories: boolean;
  text: string;
};

export type LaunchOptions = {
  tool: string;
  anchor: string;
  scope: SessionScope;
  agentInstructions: boolean;
};

export type DeletePlan = {
  room_id: number;
  title: string;
  state: RoomState;
  blocked: boolean;
  blockers: string[];
  /** The agent run or console is running; deleting stops it first. */
  active_runs: boolean;
  worktrees: { repo_id: string; path: string; blockers: string[]; ignored: string[] }[];
  findings: number;
  sessions: number;
  runs: number;
  branches: { repo_id: string; branch: string }[];
};

export type ReleasePlan = {
  room_id: number;
  blocked: boolean;
  worktrees: { repo_id: string; path: string; blockers: string[]; ignored: string[] }[];
};

/** Azure DevOps connection, without the token. */
export type AzureSettings = {
  organization: string;
  project: string;
  token_set: boolean;
  /** Folders of the global `atreon-azure` agent skill; empty when not installed. */
  skill_locations: string[];
  /** Why saving could not write the skill. */
  skill_error?: string;
};

/** A room holding simulated devices; see `devices.svelte.ts`. */
export type DeviceRoom = { id: number; name: string; devices: number };

export type DeviceSimulator = {
  /** amd64 Linux with apt-get and sudo. */
  supported: boolean;
  unsupported_reason: string | null;
  installed: boolean;
  version: string | null;
  enabled: boolean;
  limit: number;
  rooms: DeviceRoom[];
};

export type Integrations = {
  azure_devops: AzureSettings | null;
  device_simulator?: DeviceSimulator;
  /** The same shape as the simulator's; each room holding a browser counts once. */
  room_browser?: DeviceSimulator;
};

/** Every work item linked to a room, in the order they were linked. */
export type AzureLinks = { links: AzureSnapshot[] };

/** One linked work item: a snapshot, refreshed on request. */
export type AzureSnapshot = {
  root: number;
  tree: boolean;
  organization: string;
  project: string;
  fetched_at: string;
  truncated: boolean;
  items: {
    id: number;
    kind: string;
    title: string;
    state: string;
    assigned_to: string | null;
    parent: number | null;
    depth: number;
    url: string;
    /** Plain text: never render it as HTML. */
    summary: string | null;
  }[];
};

const TOKEN_KEY = 'atreon.token';

export function getToken(): string | null {
  try {
    return localStorage.getItem(TOKEN_KEY);
  } catch {
    return null;
  }
}

export function setToken(token: string): void {
  try {
    localStorage.setItem(TOKEN_KEY, token);
  } catch {
    // Storage can be unavailable (private mode); the session still works
    // until the page is reloaded.
  }
  memoryToken = token;
}

export function clearToken(): void {
  try {
    localStorage.removeItem(TOKEN_KEY);
  } catch {
    // ignore
  }
  memoryToken = null;
}

let memoryToken: string | null = null;

function currentToken(): string {
  return memoryToken ?? getToken() ?? '';
}

/** The web UI's Update button (developer channel); see `routes/Updates.svelte`. */
export type UpdateJobState =
  | 'building'
  | 'waiting'
  | 'installing'
  | 'restarting'
  | 'succeeded'
  | 'failed'
  | 'cancelled';

export type UpdateJob = {
  id: string;
  repository: string;
  branch: string;
  target: string;
  from: string | null;
  state: UpdateJobState;
  stop_sessions: boolean;
  error: string | null;
  backup: string | null;
  started_at: string;
  updated_at: string;
};

export type UpdateStatus = {
  version: string;
  commit: string | null;
  dirty: boolean;
  channel: 'developer' | 'unavailable';
  reason: string | null;
  repository: string | null;
  branch: string | null;
  job: UpdateJob | null;
  can_roll_back: boolean;
};

export type UpdateCommit = { commit: string; subject: string; author: string; date: string };

export type UpdateCheck = {
  target: string;
  up_to_date: boolean;
  ahead: number | null;
  commits: UpdateCommit[];
  /** The running commit, when the repository has it. */
  current: UpdateCommit | null;
};

export class ApiError extends Error {
  constructor(
    readonly status: number,
    readonly code: string,
    message: string,
  ) {
    super(message);
  }
}

export function isConnectionError(error: unknown): boolean {
  return error instanceof ApiError && (
    error.status === 0 ||
    (error.code === 'http_error' && [502, 503, 504].includes(error.status))
  );
}

/** How long quick reads may take before the UI reports the server as not answering. */
const QUICK_TIMEOUT_MS = 20_000;

async function request<T>(method: string, path: string, body?: unknown, timeoutMs?: number): Promise<T> {
  const headers: Record<string, string> = { Authorization: `Bearer ${currentToken()}` };
  if (body !== undefined) headers['Content-Type'] = 'application/json';
  let res: Response;
  try {
    res = await fetch(`/api/v1${path}`, {
      method,
      headers,
      body: body === undefined ? undefined : JSON.stringify(body),
      signal: timeoutMs ? AbortSignal.timeout(timeoutMs) : undefined,
    });
  } catch (e) {
    if (e instanceof DOMException && e.name === 'TimeoutError') {
      throw new ApiError(0, 'timeout', `The server did not answer within ${timeoutMs! / 1000} s.`);
    }
    throw new ApiError(0, 'network', `Could not reach the server (${e instanceof Error ? e.message : e}).`);
  }
  if (res.status === 204) return undefined as T;
  const data = await res.json().catch(() => null);
  if (!res.ok) {
    throw new ApiError(
      res.status,
      data?.error?.code ?? 'http_error',
      data?.error?.message ?? res.statusText,
    );
  }
  return data as T;
}

export const api = {
  instance: () => request<Instance>('GET', '/instance'),
  settings: () => request<Settings>('GET', '/settings', undefined, QUICK_TIMEOUT_MS),
  /** An empty or `null` `docsUrl` goes back to the config's address. */
  saveSettings: (docsUrl: string | null, showSessions: boolean) =>
    request<Settings>('PUT', '/settings', { docs_url: docsUrl, show_sessions: showSessions }),
  saveInstructions: (field: 'agent_instructions' | 'plan_skill', text: string) =>
    request<Settings>('PUT', '/settings/instructions', { [field]: text }),

  updateStatus: () => request<UpdateStatus>('GET', '/system/update', undefined, QUICK_TIMEOUT_MS),
  /** Fetches the source repository; may take a while on a slow network. */
  checkUpdate: () => request<UpdateCheck>('POST', '/system/update/check'),
  startUpdate: (key: string, target: string, stopSessions: boolean) =>
    request<UpdateJob>('POST', '/system/update', { key, target, stop_sessions: stopSessions }),
  updateStopSessions: () => request<UpdateJob>('POST', '/system/update/stop-sessions'),
  cancelUpdate: () => request<UpdateJob>('POST', '/system/update/cancel'),
  rollBack: (key: string, stopSessions: boolean) =>
    request<UpdateJob>('POST', '/system/update/roll-back', { key, stop_sessions: stopSessions }),
  updateLog: (offset: number) =>
    request<{ text: string; offset: number }>('GET', `/system/update/log?offset=${offset}`, undefined, QUICK_TIMEOUT_MS),

  repositories: () => request<Repository[]>('GET', '/repositories'),
  /** `id` is optional: when blank, the server derives it from the URL. */
  cloneRepository: (id: string, url: string, frontend: boolean) =>
    request<Repository>('POST', '/repositories', id ? { id, url, frontend } : { url, frontend }),
  githubRepository: (id: string) =>
    request<{ id: string; url: string; base: string | null }>(
      'GET', `/repositories/${encodeURIComponent(id)}/github`,
    ),
  editRepository: (id: string, name: string, base: string | null, githubUrl: string | null) =>
    request<Repository>('PUT', `/repositories/${encodeURIComponent(id)}`, {
      id: name, base, github_url: githubUrl,
    }),
  fetchRepository: (id: string) =>
    request<void>('POST', `/repositories/${encodeURIComponent(id)}/fetch`),
  branches: (id: string) =>
    request<Branch[]>('GET', `/repositories/${encodeURIComponent(id)}/branches`),
  /** Clone a failed repository again, optionally from another URL. */
  retryClone: (id: string, url: string) =>
    request<Repository>('POST', `/repositories/${encodeURIComponent(id)}/retry`, {
      url: url || null,
    }),
  removeRepository: (id: string) =>
    request<void>('DELETE', `/repositories/${encodeURIComponent(id)}`),

  rooms: () => request<Room[]>('GET', '/rooms', undefined, QUICK_TIMEOUT_MS),
  room: (id: number) => request<Room>('GET', `/rooms/${id}`),
  createRoom: (options: {
    title: string;
    kind: RoomKind;
    id: number | null;
    branch: string | null;
    /** Work on `branch` as it already is (local, or created from origin). */
    existing_branch?: boolean;
    /** A pre-room: detached worktrees at each base, no branch. */
    pre_room?: boolean;
    repositories: { repo_id: string; base_ref: string }[];
  }) => request<Room>('POST', '/rooms', options),
  discardPlan: (id: number) => request<DiscardPlan>('GET', `/rooms/${id}/discard-plan`),
  /** Deletes a pre-room and every change in its worktrees. */
  discardRoom: (id: number, stopRuns = false) =>
    request<void>('POST', `/rooms/${id}/discard`, { stop_runs: stopRuns }),
  closeRoom: (id: number) => request<Room>('POST', `/rooms/${id}/close`),
  reopenRoom: (id: number) => request<Room>('POST', `/rooms/${id}/reopen`),
  retryRoom: (id: number) => request<Room>('POST', `/rooms/${id}/retry`),
  releasePlan: (id: number) => request<ReleasePlan>('GET', `/rooms/${id}/release-plan`),
  releaseRoom: (id: number) => request<Room>('POST', `/rooms/${id}/release`),
  deletePlan: (id: number) => request<DeletePlan>('GET', `/rooms/${id}/delete-plan`),
  /** `confirm` must be the room ID, as typed by the operator. */
  deleteRoom: (id: number, confirm: string, stopRuns = false) =>
    request<void>('DELETE', `/rooms/${id}`, { confirm, stop_runs: stopRuns }),

  tools: () => request<Tool[]>('GET', '/tools'),
  runs: (room: number) => request<Run[]>('GET', `/rooms/${room}/runs`),
  sessions: (room: number) => request<Session[]>('GET', `/rooms/${room}/sessions`),
  ports: (room: number) => request<RoomPort[]>('GET', `/rooms/${room}/ports`),
  scripts: (room: number) => request<RepoScripts[]>('GET', `/rooms/${room}/scripts`),
  changes: (room: number) => request<RepoChanges[]>('GET', `/rooms/${room}/changes`),
  changeOriginal: (room: number, repo: string, path: string, scope: ChangeScope) =>
    request<Original>(
      'GET',
      `/rooms/${room}/changes/original?${new URLSearchParams({ repo, path, scope })}`,
    ),
  acceptChange: (room: number, repo: string, path: string, scope: ChangeScope) =>
    request<void>('POST', `/rooms/${room}/changes/accept`, { repo, path, scope }),
  unacceptChange: (room: number, repo: string, path: string, scope: ChangeScope) =>
    request<void>('POST', `/rooms/${room}/changes/unaccept`, { repo, path, scope }),
  rejectChange: (room: number, repo: string, path: string, scope: ChangeScope) =>
    request<{ backup: string | null }>('POST', `/rooms/${room}/changes/reject`, {
      repo,
      path,
      scope,
    }),
  /** What each live run appears to be doing, by run ID. */
  activity: () => request<Record<string, Activity>>('GET', '/activity'),
  attention: () => request<Record<string, RunAttention>>('GET', '/attention', undefined, QUICK_TIMEOUT_MS),
  /** The newest pull request of each room branch, read with gh. */
  pullRequests: () => request<PullRequests>('GET', '/pull-requests'),
  /** Titles the agents gave their conversations, by session ID. */
  sessionTitles: (room: number) =>
    request<Record<string, string>>('GET', `/rooms/${room}/sessions/titles`),
  /** `handoffPrompt`: the exact previewed text the operator confirmed. */
  launch: (
    room: number,
    options: LaunchOptions,
    idempotencyKey: string,
    handoff?: { text: string; describeRepositories: boolean },
  ) =>
    request<Run>('POST', `/rooms/${room}/runs`, {
      tool: options.tool,
      anchor: options.anchor,
      scope: options.scope,
      agent_instructions: options.agentInstructions,
      handoff_prompt: handoff?.text,
      handoff_describe_repositories: handoff?.describeRepositories ?? false,
      idempotency_key: idempotencyKey,
      rows: 32,
      cols: 120,
    }),
  /** Continue `session`; `handoff` sends the confirmed text as its next message. */
  resume: (
    room: number,
    session: Session,
    agentInstructions: boolean,
    idempotencyKey: string,
    handoff?: { text: string; describeRepositories: boolean },
  ) =>
    request<Run>('POST', `/rooms/${room}/runs`, {
      tool: session.tool,
      resume_session: session.id,
      agent_instructions: agentInstructions,
      handoff_prompt: handoff?.text,
      handoff_describe_repositories: handoff?.describeRepositories ?? false,
      idempotency_key: idempotencyKey,
      rows: 32,
      cols: 120,
    }),

  findings: (room: number) => request<Findings>('GET', `/rooms/${room}/findings`),
  createFinding: (room: number, finding: NewFinding) =>
    request<Finding>('POST', `/rooms/${room}/findings`, finding),
  setFindingStatus: (room: number, finding: string, status: FindingStatus) =>
    request<Finding>(
      'POST',
      `/rooms/${room}/findings/${encodeURIComponent(finding)}/status`,
      { status },
    ),
  previewHandoff: (
    room: number,
    options: {
      tool: string;
      anchor: string;
      scope: SessionScope;
      describe_repositories: boolean;
      resume_session?: string;
    },
  ) => request<HandoffPreview>('POST', `/rooms/${room}/handoff/preview`, options),
  run: (id: string) => request<Run>('GET', `/runs/${id}`, undefined, QUICK_TIMEOUT_MS),
  /** Starts the agent's native sign-in, or returns the running one. */
  startSignIn: (tool: string, rows: number, cols: number) =>
    request<SignIn>('POST', `/tools/${encodeURIComponent(tool)}/sign-in`, { rows, cols }),
  signIn: (tool: string) => request<SignIn>('GET', `/tools/${encodeURIComponent(tool)}/sign-in`),
  stopSignIn: (tool: string) =>
    request<SignIn>('POST', `/tools/${encodeURIComponent(tool)}/sign-in/stop`),
  /** Runs the agent's official installer in a terminal of its own. */
  startInstall: (tool: string, rows: number, cols: number) =>
    request<SignIn>('POST', `/tools/${encodeURIComponent(tool)}/install`, { rows, cols }),
  install: (tool: string) => request<SignIn>('GET', `/tools/${encodeURIComponent(tool)}/install`),
  stopInstall: (tool: string) =>
    request<SignIn>('POST', `/tools/${encodeURIComponent(tool)}/install/stop`),
  /** Every agent's orchestrator and subagents. */
  agentsConfig: () => request<AgentsConfig>('GET', '/agents'),
  /** Writes a new subagent, turned on; never replaces one. */
  createSubagent: (tool: string, name: string, input: SubagentInput) =>
    request<{ location: string }>('POST', `/agents/${encodeURIComponent(tool)}/subagents`, { name, ...input }),
  subagent: (tool: string, name: string) =>
    request<SubagentDetail>(
      'GET',
      `/agents/${encodeURIComponent(tool)}/subagents/${encodeURIComponent(name)}`,
    ),
  /** Saves a subagent; `version` is from `subagent()`. */
  updateSubagent: (tool: string, name: string, input: SubagentInput, version: string) =>
    request<{ location: string }>(
      'PUT',
      `/agents/${encodeURIComponent(tool)}/subagents/${encodeURIComponent(name)}`,
      { ...input, version },
    ),
  deleteSubagent: (tool: string, name: string, version: string) =>
    request<{ location: string }>(
      'DELETE',
      `/agents/${encodeURIComponent(tool)}/subagents/${encodeURIComponent(name)}`,
      { version },
    ),
  /** Turns a subagent on or off (its file moves; nothing in it changes). */
  setSubagentEnabled: (tool: string, name: string, enabled: boolean) =>
    request<{ location: string }>(
      'PUT',
      `/agents/${encodeURIComponent(tool)}/subagents/${encodeURIComponent(name)}/enabled`,
      { enabled },
    ),
  /** Installs the default subagents that are missing. */
  installDefaultSubagents: (tool: string) =>
    request<{ installed: string[]; skipped: string[] }>(
      'POST',
      `/agents/${encodeURIComponent(tool)}/defaults`,
      {},
    ),
  /**
   * Turns an orchestrator on or off. `instructions` absent keeps the text,
   * `null` goes back to the hub's default text.
   */
  setOrchestrator: (tool: string, enabled: boolean, instructions?: string | null) =>
    request<AgentsConfig>(
      'PUT',
      `/agents/${encodeURIComponent(tool)}/orchestrator`,
      instructions === undefined ? { enabled } : { enabled, instructions },
    ),
  skills: () => request<Skills>('GET', '/skills'),
  /** Writes a new skill for the chosen agents; never replaces one. */
  createSkill: (skill: { name: string; description: string; body: string; tools: string[] }) =>
    request<{ locations: string[] }>('POST', '/skills', skill),
  skill: (name: string) => request<SkillDetail>('GET', `/skills/${encodeURIComponent(name)}`),
  /**
   * Saves every copy and gives the skill to exactly the chosen agents: new
   * copies for new agents, removed copies for agents left out. `version`
   * is from `skill()`.
   */
  updateSkill: (
    name: string,
    update: { description: string; body: string; tools: string[]; version: string },
  ) => request<SkillChange>('PUT', `/skills/${encodeURIComponent(name)}`, update),
  /** Deletes every copy in the service user's home; `version` is from `skill()`. */
  deleteSkill: (name: string, version: string) =>
    request<SkillChange>('DELETE', `/skills/${encodeURIComponent(name)}`, { version }),
  stopRun: (id: string) => request<Run>('POST', `/runs/${id}/stop`),
  /** The operator opened or interacted with the run: finished work is reviewed. */
  runSeen: (id: string) => request<void>('POST', `/runs/${id}/seen`),
  integrations: () => request<Integrations>('GET', '/integrations'),
  /** Leave `pat` out to keep the saved token. */
  saveAzure: (organization: string, project: string, pat?: string) =>
    request<AzureSettings>('PUT', '/integrations/azure-devops', { organization, project, pat }),
  removeAzure: () => request<void>('DELETE', '/integrations/azure-devops'),
  /** Turning it off closes every device, and with them their sign-ins. */
  setDeviceSimulator: (enabled: boolean) =>
    request<DeviceSimulator>('PUT', '/integrations/device-simulator', { enabled }),
  /** Turning it off closes every room's browser, and with them their sign-ins. */
  setRoomBrowser: (enabled: boolean) =>
    request<DeviceSimulator>('PUT', '/integrations/room-browser', { enabled }),
  /** Tests the values without saving them; returns the project's work item types. */
  testAzure: (organization: string, project: string, pat?: string) =>
    request<{ work_item_types: string[] }>('POST', '/integrations/azure-devops/test', {
      organization,
      project,
      pat,
    }),
  roomAzure: (roomId: number) => request<AzureLinks>('GET', `/rooms/${roomId}/azure`),
  linkAzure: (roomId: number, id: number, tree: boolean) =>
    request<AzureLinks>('POST', `/rooms/${roomId}/azure`, { id, tree }),
  refreshAzure: (roomId: number) => request<AzureLinks>('POST', `/rooms/${roomId}/azure/refresh`),
  unlinkAzure: (roomId: number, id: number) =>
    request<AzureLinks>('DELETE', `/rooms/${roomId}/azure/${id}`),
  /** Opens the room's console: a shell in one worktree, beside the agent. */
  openConsole: (roomId: number, anchor: string, idempotencyKey: string) =>
    request<Run>('POST', `/rooms/${roomId}/console`, {
      anchor,
      idempotency_key: idempotencyKey,
      rows: 10,
      cols: 120,
    }),

  filePlaces: () => request<FilePlaces>('GET', '/files/places', undefined, QUICK_TIMEOUT_MS),
  /** A folder by absolute path; `~` stands for the service user's home. */
  listDir: (path: string) =>
    request<Folder>('GET', `/files/list?${new URLSearchParams({ path })}`, undefined, QUICK_TIMEOUT_MS),
  createFileEntry: (dir: string, name: string, kind: FileEntry['kind']) =>
    request<{ path: string }>('POST', '/files/entry', { dir, name, kind }),
  readFile: (path: string) =>
    request<FileData>('GET', `/files/file?${new URLSearchParams({ path })}`, undefined, QUICK_TIMEOUT_MS),
  /** Fails with 409 `file_changed` when the file is no longer `version`. */
  /** Files and folders under `path` whose name contains `q`. */
  searchFiles: (path: string, q: string) =>
    request<FileSearch>('GET', `/files/search?${new URLSearchParams({ path, q })}`),
  writeFile: (path: string, version: string, content: string) =>
    request<{ version: string; size: number }>('PUT', '/files/file', { path, version, content }),
};

/** Where the file explorer starts, and the agents' configuration folders. */
export type FilePlaces = {
  /** The instance's managed root. */
  home: string;
  rooms: string;
  agents: { label: string; path: string }[];
};

export type FileEntry = {
  name: string;
  kind: 'dir' | 'file';
  size: number | null;
  link: boolean;
  /** Where a shortcut leads, as an absolute path. */
  target?: string;
  /** Shown instead of the name, such as a room's title. */
  label?: string;
};

export type FileSearch = {
  hits: { path: string; name: string; kind: 'dir' | 'file'; size: number | null }[];
  /** The search stopped early; there may be more. */
  truncated: boolean;
};

export type Folder = {
  path: string;
  /** The folder above, while it is still in the explorer. */
  parent: string | null;
  writable: boolean;
  entries: FileEntry[];
  truncated: boolean;
};

export type FileData = {
  kind: 'text' | 'binary' | 'too_large';
  size: number;
  content: string | null;
  version: string | null;
  writable: boolean;
};

/**
 * Saves a file, or a folder as a ZIP archive, from the server to this
 * computer. The server checks it and returns a one-time link, which the
 * browser downloads as it arrives.
 */
export async function downloadFile(path: string): Promise<void> {
  const { url } = await request<{ url: string }>('POST', '/files/download', { path });
  const a = document.createElement('a');
  a.href = url;
  document.body.append(a);
  a.click();
  a.remove();
}

/**
 * Sends a file from this computer to a folder on the server, at `name`,
 * which may include subfolders (`assets/logo.png`); missing ones are
 * created. Fails with 409 `file_exists` when the file exists and `replace`
 * is false.
 */
export function uploadFile(
  dir: string,
  name: string,
  file: File,
  replace: boolean,
  onProgress?: (fraction: number) => void,
): Promise<{ path: string; size: number }> {
  return new Promise((resolve, reject) => {
    const xhr = new XMLHttpRequest();
    const query = new URLSearchParams({ dir, name, replace: String(replace) });
    xhr.open('POST', `/api/v1/files/upload?${query}`);
    xhr.setRequestHeader('Authorization', `Bearer ${currentToken()}`);
    xhr.setRequestHeader('Content-Type', 'application/octet-stream');
    xhr.upload.onprogress = (e) => e.lengthComputable && onProgress?.(e.loaded / e.total);
    xhr.onerror = () => reject(new ApiError(0, 'network', 'The upload could not reach the server.'));
    xhr.onload = () => {
      let data: any = null;
      try {
        data = JSON.parse(xhr.responseText);
      } catch {
        // Not JSON; the status says enough.
      }
      if (xhr.status >= 200 && xhr.status < 300) resolve(data);
      else reject(new ApiError(xhr.status, data?.error?.code ?? 'http_error', data?.error?.message ?? xhr.statusText));
    };
    xhr.send(file);
  });
}

/**
 * Saves an image pasted into a run's terminal, or a file dropped on it
 * (`name` given), in its room, and returns the saved file's path on the
 * server.
 */
export async function pasteImage(runId: string, image: Blob, name?: string): Promise<string> {
  let res: Response;
  const query = name ? `?${new URLSearchParams({ name })}` : '';
  try {
    res = await fetch(`/api/v1/runs/${encodeURIComponent(runId)}/paste${query}`, {
      method: 'POST',
      headers: { Authorization: `Bearer ${currentToken()}`, 'Content-Type': 'application/octet-stream' },
      body: image,
    });
  } catch (e) {
    throw new ApiError(0, 'network', `Could not reach the server (${e instanceof Error ? e.message : e}).`);
  }
  const data = await res.json().catch(() => null);
  if (!res.ok) {
    throw new ApiError(res.status, data?.error?.code ?? 'http_error', data?.error?.message ?? res.statusText);
  }
  return data.path as string;
}

export function terminalUrl(runId: string): string {
  const scheme = location.protocol === 'https:' ? 'wss' : 'ws';
  return `${scheme}://${location.host}/api/v1/runs/${encodeURIComponent(runId)}/terminal`;
}

export function terminalAuthMessage(): string {
  return JSON.stringify({ type: 'auth', token: currentToken() });
}

export function devicesUrl(roomId: number): string {
  const scheme = location.protocol === 'https:' ? 'wss' : 'ws';
  return `${scheme}://${location.host}/api/v1/rooms/${roomId}/devices/stream`;
}

/** The room's desktop browser; it takes the same messages as the devices. */
export function browserUrl(roomId: number): string {
  const scheme = location.protocol === 'https:' ? 'wss' : 'ws';
  return `${scheme}://${location.host}/api/v1/rooms/${roomId}/browser/stream`;
}

export function devicesAuthMessage(): string {
  return JSON.stringify({ t: 'auth', token: currentToken() });
}

export function errorMessage(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/** A unique key per user action, so a retried request never starts twice. */
export function newIdempotencyKey(): string {
  if (typeof crypto !== 'undefined' && 'randomUUID' in crypto) return crypto.randomUUID();
  return `${Date.now()}-${Math.random().toString(16).slice(2)}`;
}

/**
 * Preview of the repository ID the server derives from a URL when no ID is
 * given. Mirrors `RepoId::from_remote_url` in atreon-core; the server's result
 * is authoritative.
 */
export function deriveRepoId(url: string): string {
  const withoutQuery = url.trim().split(/[?#]/)[0] ?? '';
  const trimmed = withoutQuery.replace(/[/\\]+$/, '');
  const scheme = trimmed.indexOf('://');
  if (scheme >= 0 && !trimmed.slice(scheme + 3).includes('/')) return '';
  const last = trimmed.split(/[/:\\]/).pop() ?? '';
  const name = last.toLowerCase().endsWith('.git') ? last.slice(0, -4) : last;
  let id = '';
  for (const ch of name.toLowerCase()) {
    if (/[a-z0-9]/.test(ch)) id += ch;
    else if (id && !id.endsWith('-')) id += '-';
  }
  return id.slice(0, 64).replace(/-+$/, '');
}

const ACCENTS: Record<string, string> = {
  à: 'a', á: 'a', â: 'a', ã: 'a', ä: 'a', å: 'a',
  è: 'e', é: 'e', ê: 'e', ë: 'e',
  ì: 'i', í: 'i', î: 'i', ï: 'i',
  ò: 'o', ó: 'o', ô: 'o', õ: 'o', ö: 'o',
  ù: 'u', ú: 'u', û: 'u', ü: 'u',
  ñ: 'n', ç: 'c', ý: 'y', ÿ: 'y',
};

/**
 * Preview of the branch the server generates for a room: mirrors
 * `RoomKind::default_branch` in atreon-core. The server's result is
 * authoritative.
 */
export function defaultBranch(kind: RoomKind, title: string, id: number | null): string {
  let slug = '';
  for (const raw of title.toLowerCase()) {
    const ch = ACCENTS[raw] ?? raw;
    if (/^[a-z0-9]$/.test(ch)) slug += ch;
    else if (slug && !slug.endsWith('-')) slug += '-';
  }
  slug = slug.replace(/-+$/, '');
  if (slug.length > 60) {
    slug = slug.slice(0, 60);
    const cut = slug.lastIndexOf('-');
    if (cut >= 0) slug = slug.slice(0, cut);
  }
  const name = slug ? (id ? `${id}-${slug}` : slug) : id ? `room-${id}` : 'room-<id>';
  return `${BRANCH_PREFIX[kind]}/${name}`;
}
