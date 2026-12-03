<script lang="ts">
  import { onMount } from 'svelte';
  import {
    api,
    errorMessage,
    newIdempotencyKey,
    type Findings,
    type HandoffState,
    type LaunchOptions,
    type ReleasePlan,
    type Run,
    type Session,
    type SessionScope,
    type Task,
    type Tool,
  } from '../lib/api';
  import { go } from '../lib/router.svelte';
  import DeleteTaskModal from '../lib/DeleteTaskModal.svelte';
  import FindingsCard from '../lib/FindingsCard.svelte';
  import HandoffCard from '../lib/HandoffCard.svelte';
  import StateBadge from '../lib/StateBadge.svelte';

  let { id }: { id: number } = $props();

  let task = $state<Task | null>(null);
  let runs = $state<Run[]>([]);
  let sessions = $state<Session[]>([]);
  let tools = $state<Tool[]>([]);
  let toolName = $state('');
  let scope = $state<SessionScope>('task');

  const tool = $derived(tools.find((t) => t.name === toolName));
  let error = $state('');
  let busy = $state(false);
  let plan = $state<ReleasePlan | null>(null);
  let deleting = $state(false);
  let anchor = $state('');
  let findings = $state<Findings>({ findings: [], invalid: [] });
  let handoff = $state<HandoffState | null>(null);
  let filesError = $state('');

  // Whether agents are told how to record findings (`--append-system-prompt`).
  // Remembered in this browser only.
  const INSTRUCTIONS_KEY = 'atreon.agentInstructions';
  function readInstructions(): boolean {
    try {
      return localStorage.getItem(INSTRUCTIONS_KEY) !== 'off';
    } catch {
      return true;
    }
  }
  let agentInstructions = $state(readInstructions());
  $effect(() => {
    try {
      localStorage.setItem(INSTRUCTIONS_KEY, agentInstructions ? 'on' : 'off');
    } catch {
      // Storage unavailable; the choice lasts until reload.
    }
  });

  // Tools that cannot reach other worktrees always start anchor-only.
  const options = $derived<LaunchOptions>({
    tool: toolName,
    anchor,
    scope: tool?.supports_extra_dirs ? scope : 'anchor',
    agentInstructions,
  });

  // Default anchor: "frontend" if present, else the first repository ID in
  // ASCII order (the same rule the adapters document).
  function defaultAnchor(t: Task): string {
    const ids = t.members.map((m) => m.repo_id).sort();
    return ids.includes('frontend') ? 'frontend' : (ids[0] ?? '');
  }

  async function load() {
    try {
      let all: Session[];
      [task, runs, all, tools] = await Promise.all([
        api.task(id),
        api.runs(id),
        api.sessions(id),
        api.tools(),
      ]);
      // Consoles are recorded as sessions too, but are not conversations.
      sessions = all.filter((s) => !s.last_run?.console);
      if (!anchor && task) anchor = defaultAnchor(task);
      if (!toolName) toolName = tools.find((t) => t.available)?.name ?? '';
    } catch (e) {
      error = errorMessage(e);
    }
    await loadFiles();
  }

  // Findings and the handoff are files; a problem reading them must not
  // hide the rest of the task.
  async function loadFiles() {
    try {
      [findings, handoff] = await Promise.all([api.findings(id), api.handoff(id)]);
      filesError = '';
    } catch (e) {
      filesError = errorMessage(e);
    }
  }

  async function act(action: () => Promise<unknown>) {
    busy = true;
    error = '';
    try {
      await action();
    } catch (e) {
      error = errorMessage(e);
    } finally {
      busy = false;
      await load();
    }
  }

  async function launch() {
    busy = true;
    error = '';
    try {
      const run = await api.launch(id, options, newIdempotencyKey());
      go(`/runs/${run.id}`);
    } catch (e) {
      error = errorMessage(e);
      busy = false;
    }
  }

  async function resume(session: Session) {
    busy = true;
    error = '';
    try {
      const run = await api.resume(id, session, agentInstructions, newIdempotencyKey());
      go(`/runs/${run.id}`);
    } catch (e) {
      error = errorMessage(e);
      busy = false;
    }
  }

  function canResume(session: Session): boolean {
    const t = tools.find((x) => x.name === session.tool);
    return (
      !!t?.available &&
      t.supports_resume &&
      !!session.native_session_id &&
      task?.state === 'ready' &&
      !task.active_run
    );
  }

  async function checkRelease() {
    plan = null;
    await act(async () => {
      plan = await api.releasePlan(id);
    });
  }

  onMount(load);
</script>

{#if task}
  <p><a href="#/tasks">← Tasks</a></p>
  <div class="title">
    <h1>Task {task.id}: {task.title}</h1>
    <span class="badge">{task.kind}</span>
    <StateBadge state={task.state} />
  </div>

  {#if task.last_error}<pre class="card error">{task.last_error}</pre>{/if}
  {#if error}<p class="error">{error}</p>{/if}

  <div class="card">
    <h2>Worktrees</h2>
    <table>
      <thead><tr><th>Repository</th><th>Branch</th><th>Base</th><th>State</th><th>Path</th></tr></thead>
      <tbody>
        {#each task.members as m (m.repo_id)}
          <tr>
            <td><strong>{m.repo_id}</strong></td>
            <td class="mono">{m.branch}</td>
            <td class="mono">{m.base_ref} <span class="muted">({m.base_commit.slice(0, 10)})</span></td>
            <td><StateBadge state={m.state} /></td>
            <td class="mono path">{m.path}</td>
          </tr>
        {/each}
      </tbody>
    </table>
  </div>

  <div class="card">
    <h2>Agent</h2>
    {#if task.active_run}
      <p><a href="#/runs/{task.active_run}">Open the running terminal →</a></p>
    {:else if task.state === 'ready'}
      <div class="row">
        <label>
          Tool
          <select bind:value={toolName}>
            {#each tools as t (t.name)}
              <option value={t.name} disabled={!t.available}>
                {t.name}{t.version ? ` ${t.version}` : ''}{t.available ? '' : ' (unavailable)'}
              </option>
            {/each}
          </select>
        </label>
        <label>
          Anchor worktree
          <select bind:value={anchor}>
            {#each task.members as m (m.repo_id)}
              <option value={m.repo_id}>{m.repo_id}</option>
            {/each}
          </select>
        </label>
        {#if tool?.supports_extra_dirs && task.members.length > 1}
          <label>
            Access
            <select bind:value={scope}>
              <option value="task">All task worktrees</option>
              <option value="anchor">Anchor only</option>
            </select>
          </label>
        {/if}
        <button class="primary" disabled={busy || !anchor || !tool?.available} onclick={launch}>
          Start {toolName}
        </button>
        <span class="badge ok" title="Start always opens a new conversation; use Resume below to continue one"
          >New session</span
        >
      </div>
      {#if tool?.supports_system_prompt}
        <label class="inline">
          <input type="checkbox" bind:checked={agentInstructions} />
          Tell the agent how to record findings (<code>atreon finding add</code>)
        </label>
      {/if}
      {#if tool?.problem}<p class="warn-text">⚠ {tool.problem}</p>{/if}
      <p class="muted">
        The agent starts in the anchor worktree
        {#if tool?.supports_extra_dirs && scope === 'task' && task.members.length > 1}
          and may also use the other task worktrees
        {/if}. Its own approval prompts stay in charge of what it does.
      </p>
    {:else}
      <p class="muted">Agents can only start while the task is ready.</p>
    {/if}
  </div>

  {#if filesError}
    <p class="card error">Could not read findings or handoff: {filesError}</p>
  {/if}
  <FindingsCard {task} {findings} onchange={loadFiles} />
  {#if handoff}
    <HandoffCard
      {task}
      current={handoff}
      {findings}
      {sessions}
      {tools}
      {tool}
      {options}
      canLaunch={task.state === 'ready' && !task.active_run}
      onchange={loadFiles}
    />
  {/if}

  <div class="card">
    <h2>Lifecycle</h2>
    <div class="row">
      {#if task.state === 'ready'}
        <button
          disabled={busy || !!task.active_run || !!task.active_console}
          title={task.active_console ? 'End the console first' : ''}
          onclick={() => act(() => api.closeTask(id))}
        >
          Close task
        </button>
      {/if}
      {#if task.state === 'closed'}
        <button disabled={busy} onclick={() => act(() => api.reopenTask(id))}>Reopen</button>
      {/if}
      {#if task.state === 'provision_failed'}
        <button disabled={busy} onclick={() => act(() => api.retryTask(id))}>Retry provisioning</button>
      {/if}
      {#if task.state === 'closed' || task.state === 'provision_failed'}
        <button disabled={busy} onclick={checkRelease}>Check release…</button>
      {/if}
      {#if task.state !== 'provisioning'}
        <button class="danger" disabled={busy} onclick={() => (deleting = true)}>Delete task…</button>
      {/if}
    </div>

    {#if plan}
      <div class="plan">
        <h3>Release checks</h3>
        {#if plan.worktrees.length === 0}
          <p class="muted">No worktrees remain to remove.</p>
        {/if}
        {#each plan.worktrees as w (w.repo_id)}
          <div class="check">
            <strong>{w.repo_id}</strong> <span class="mono muted">{w.path}</span>
            {#if w.blockers.length > 0}
              <ul class="error">
                {#each w.blockers as b, i (i)}<li>{b}</li>{/each}
              </ul>
            {:else if w.ignored.length > 0}
              <p>These ignored paths will be deleted:</p>
              <ul class="mono">
                {#each w.ignored as p (p)}<li>{p}</li>{/each}
              </ul>
            {:else}
              <p class="muted">Clean; no ignored files.</p>
            {/if}
          </div>
        {/each}
        {#if plan.blocked}
          <p class="error">Resolve the items above, then check again.</p>
        {:else}
          <p class="muted">Branches, base checkouts and the task's private files are kept.</p>
          <button
            class="danger"
            disabled={busy}
            onclick={() =>
              act(async () => {
                await api.releaseTask(id);
                plan = null;
              })}
          >
            Remove worktrees
          </button>
        {/if}
      </div>
    {/if}
  </div>

  <div class="card">
    <h2>Sessions</h2>
    {#if sessions.length === 0}
      <p class="muted">No sessions yet.</p>
    {:else}
      <table>
        <thead>
          <tr><th>Tool</th><th>Anchor</th><th>Access</th><th>Runs</th><th>Last run</th><th></th></tr>
        </thead>
        <tbody>
          {#each sessions as s (s.id)}
            <tr>
              <td>{s.tool}</td>
              <td>{s.anchor_repo}</td>
              <td>{s.scope === 'task' ? 'all worktrees' : 'anchor only'}</td>
              <td>{s.runs}</td>
              <td>
                {#if s.last_run}
                  <StateBadge state={s.last_run.state} />
                  <a href="#/runs/{s.last_run.id}">view</a>
                {/if}
              </td>
              <td>
                {#if canResume(s)}
                  <button disabled={busy} onclick={() => resume(s)}>Resume</button>
                {:else if tools.find((t) => t.name === s.tool)?.supports_resume && !s.native_session_id}
                  <span class="muted" title="Linked once the tool records the conversation, usually after its first message"
                    >not linked yet</span
                  >
                {:else if tools.find((t) => t.name === s.tool)?.supports_resume === false && s.tool !== 'shell'}
                  <span class="muted" title="Use the tool's own session picker inside a run, or a handoff"
                    >no resume</span
                  >
                {/if}
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
      <p class="muted">Resume continues that exact conversation in a new run.</p>
    {/if}
  </div>

  <div class="card">
    <h2>Runs</h2>
    {#if runs.length === 0}
      <p class="muted">No runs yet.</p>
    {:else}
      <table>
        <thead><tr><th>Started</th><th>State</th><th>Version</th><th>Exit</th><th></th></tr></thead>
        <tbody>
          {#each runs as run (run.id)}
            <tr>
              <td>
                {new Date(run.started_at).toLocaleString()}
                {#if run.console}<span class="badge">console</span>{/if}
              </td>
              <td><StateBadge state={run.state} /></td>
              <td class="mono">{run.tool_version ?? ''}</td>
              <td class="mono">
                {run.exit_code ?? ''}{run.exit_signal ? `signal ${run.exit_signal}` : ''}
              </td>
              <td><a href="#/runs/{run.id}">View</a></td>
            </tr>
          {/each}
        </tbody>
      </table>
    {/if}
  </div>
  {#if deleting}
    <DeleteTaskModal
      taskId={task.id}
      ondeleted={() => go('/tasks')}
      oncancel={() => (deleting = false)}
    />
  {/if}
{:else if error}
  <p class="error">{error}</p>
{:else}
  <p class="muted">Loading…</p>
{/if}

<style>
  .title {
    display: flex;
    align-items: center;
    gap: 12px;
    margin-bottom: 12px;
  }

  .title h1 {
    margin: 0;
  }

  .path {
    word-break: break-all;
  }

  label.inline {
    flex-direction: row;
    align-items: center;
    gap: 8px;
    margin-top: 10px;
    color: var(--text);
    font-size: 14px;
  }

  .warn-text {
    color: var(--warn);
  }

  .plan {
    margin-top: 16px;
    border-top: 1px solid var(--border);
    padding-top: 12px;
  }

  .check {
    margin-bottom: 12px;
  }

  ul {
    margin: 6px 0;
  }
</style>
