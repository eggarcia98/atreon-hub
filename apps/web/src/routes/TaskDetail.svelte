<script lang="ts">
  import { onMount } from 'svelte';
  import {
    api,
    errorMessage,
    newIdempotencyKey,
    type ReleasePlan,
    type Run,
    type Task,
  } from '../lib/api';
  import { go } from '../lib/router.svelte';
  import StateBadge from '../lib/StateBadge.svelte';

  let { id }: { id: number } = $props();

  let task = $state<Task | null>(null);
  let runs = $state<Run[]>([]);
  let error = $state('');
  let busy = $state(false);
  let plan = $state<ReleasePlan | null>(null);
  let anchor = $state('');

  // Default anchor: "frontend" if present, else the first repository ID in
  // ASCII order (the same rule the adapters document).
  function defaultAnchor(t: Task): string {
    const ids = t.members.map((m) => m.repo_id).sort();
    return ids.includes('frontend') ? 'frontend' : (ids[0] ?? '');
  }

  async function load() {
    try {
      [task, runs] = await Promise.all([api.task(id), api.runs(id)]);
      if (!anchor && task) anchor = defaultAnchor(task);
    } catch (e) {
      error = errorMessage(e);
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
      const run = await api.launch(id, anchor, newIdempotencyKey(), 32, 120);
      go(`/runs/${run.id}`);
    } catch (e) {
      error = errorMessage(e);
      busy = false;
    }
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
          Anchor worktree
          <select bind:value={anchor}>
            {#each task.members as m (m.repo_id)}
              <option value={m.repo_id}>{m.repo_id}</option>
            {/each}
          </select>
        </label>
        <button class="primary" disabled={busy || !anchor} onclick={launch}>Start shell</button>
      </div>
      <p class="muted">
        Starts an interactive shell in the anchor worktree. Native agents (Claude Code, Codex,
        OpenCode) arrive in the next phase.
      </p>
    {:else}
      <p class="muted">Agents can only start while the task is ready.</p>
    {/if}
  </div>

  <div class="card">
    <h2>Lifecycle</h2>
    <div class="row">
      {#if task.state === 'ready'}
        <button disabled={busy || !!task.active_run} onclick={() => act(() => api.closeTask(id))}>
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
    <h2>Runs</h2>
    {#if runs.length === 0}
      <p class="muted">No runs yet.</p>
    {:else}
      <table>
        <thead><tr><th>Started</th><th>State</th><th>Exit</th><th></th></tr></thead>
        <tbody>
          {#each runs as run (run.id)}
            <tr>
              <td>{new Date(run.started_at).toLocaleString()}</td>
              <td><StateBadge state={run.state} /></td>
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
