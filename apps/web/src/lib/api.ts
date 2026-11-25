// Typed client for the AI Session Manager HTTP API (/api/v1).
// The bearer token lives in localStorage, which browsers separate per
// origin (scheme, host and port), so each instance profile keeps its own.

export type Instance = { name: string; id: string; version: string };

export type Repository = {
  id: string;
  remote_url: string;
  is_frontend: boolean;
  state: 'cloning' | 'ready' | 'clone_failed';
  last_error: string | null;
  created_at: string;
};

export type TaskState = 'provisioning' | 'ready' | 'closed' | 'released' | 'provision_failed';

export type Member = {
  repo_id: string;
  base_ref: string;
  base_commit: string;
  branch: string;
  state: 'pending' | 'created' | 'removing' | 'removed';
  path: string;
};

export type Task = {
  id: number;
  title: string;
  state: TaskState;
  last_error: string | null;
  created_at: string;
  updated_at: string;
  members: Member[];
  active_run: string | null;
};

export type RunState = 'starting' | 'running' | 'succeeded' | 'failed' | 'stopped' | 'interrupted';

export type Run = {
  id: string;
  session_id: string;
  task_id: number;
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
  problem: string | null;
};

export type SessionScope = 'task' | 'anchor';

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

export type ReleasePlan = {
  task_id: number;
  blocked: boolean;
  worktrees: { repo_id: string; path: string; blockers: string[]; ignored: string[] }[];
};

const TOKEN_KEY = 'aim.token';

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

export class ApiError extends Error {
  constructor(
    readonly status: number,
    readonly code: string,
    message: string,
  ) {
    super(message);
  }
}

async function request<T>(method: string, path: string, body?: unknown): Promise<T> {
  const headers: Record<string, string> = { Authorization: `Bearer ${currentToken()}` };
  if (body !== undefined) headers['Content-Type'] = 'application/json';
  const res = await fetch(`/api/v1${path}`, {
    method,
    headers,
    body: body === undefined ? undefined : JSON.stringify(body),
  });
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

  repositories: () => request<Repository[]>('GET', '/repositories'),
  /** `id` is optional: when blank, the server derives it from the URL. */
  cloneRepository: (id: string, url: string, frontend: boolean) =>
    request<Repository>('POST', '/repositories', id ? { id, url, frontend } : { url, frontend }),
  fetchRepository: (id: string) =>
    request<void>('POST', `/repositories/${encodeURIComponent(id)}/fetch`),

  tasks: () => request<Task[]>('GET', '/tasks'),
  task: (id: number) => request<Task>('GET', `/tasks/${id}`),
  createTask: (title: string, repositories: { repo_id: string; base_ref: string }[]) =>
    request<Task>('POST', '/tasks', { title, repositories }),
  closeTask: (id: number) => request<Task>('POST', `/tasks/${id}/close`),
  reopenTask: (id: number) => request<Task>('POST', `/tasks/${id}/reopen`),
  retryTask: (id: number) => request<Task>('POST', `/tasks/${id}/retry`),
  releasePlan: (id: number) => request<ReleasePlan>('GET', `/tasks/${id}/release-plan`),
  releaseTask: (id: number) => request<Task>('POST', `/tasks/${id}/release`),

  tools: () => request<Tool[]>('GET', '/tools'),
  runs: (task: number) => request<Run[]>('GET', `/tasks/${task}/runs`),
  sessions: (task: number) => request<Session[]>('GET', `/tasks/${task}/sessions`),
  launch: (
    task: number,
    options: { tool: string; anchor: string; scope: SessionScope },
    idempotencyKey: string,
  ) =>
    request<Run>('POST', `/tasks/${task}/runs`, {
      ...options,
      idempotency_key: idempotencyKey,
      rows: 32,
      cols: 120,
    }),
  resume: (task: number, session: Session, idempotencyKey: string) =>
    request<Run>('POST', `/tasks/${task}/runs`, {
      tool: session.tool,
      resume_session: session.id,
      idempotency_key: idempotencyKey,
      rows: 32,
      cols: 120,
    }),
  run: (id: string) => request<Run>('GET', `/runs/${id}`),
  stopRun: (id: string) => request<Run>('POST', `/runs/${id}/stop`),
};

export function terminalUrl(runId: string): string {
  const scheme = location.protocol === 'https:' ? 'wss' : 'ws';
  return `${scheme}://${location.host}/api/v1/runs/${encodeURIComponent(runId)}/terminal`;
}

export function terminalAuthMessage(): string {
  return JSON.stringify({ type: 'auth', token: currentToken() });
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
 * given. Mirrors `RepoId::from_remote_url` in aim-core; the server's result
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
