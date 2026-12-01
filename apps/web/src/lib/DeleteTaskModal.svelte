<script lang="ts">
  // Confirmation for deleting a task: shows exactly what goes and what
  // stays, the reasons it is blocked if any, and asks for the task ID.
  import { onMount } from 'svelte';
  import { api, errorMessage, type DeletePlan } from './api';

  let {
    taskId,
    ondeleted,
    oncancel,
  }: { taskId: number; ondeleted: () => void; oncancel: () => void } = $props();

  let plan = $state<DeletePlan | null>(null);
  let error = $state('');
  let typed = $state('');
  let busy = $state(false);

  async function load() {
    error = '';
    try {
      plan = await api.deletePlan(taskId);
    } catch (e) {
      error = errorMessage(e);
    }
  }

  async function confirmDelete() {
    busy = true;
    error = '';
    try {
      await api.deleteTask(taskId, typed.trim());
      ondeleted();
    } catch (e) {
      error = errorMessage(e);
      busy = false;
      await load();
    }
  }

  const plural = (n: number, word: string) => `${n} ${word}${n === 1 ? '' : 's'}`;

  onMount(load);
</script>

<div class="backdrop" role="presentation" onclick={oncancel}></div>
<div class="modal card" role="dialog" aria-modal="true" aria-labelledby="delete-title">
  <h2 id="delete-title">Delete task {taskId}{plan ? `: ${plan.title}` : ''}</h2>
  {#if error}<p class="error">{error}</p>{/if}

  {#if !plan}
    <p class="muted">Checking the task…</p>
  {:else if plan.blocked}
    <p class="error">This task cannot be deleted yet:</p>
    <ul class="error">
      {#each plan.blockers as b, i (i)}<li>{b}</li>{/each}
    </ul>
    <p class="muted">Nothing was changed. Resolve these, then try again.</p>
    <div class="row">
      <button onclick={load}>Check again</button>
      <button onclick={oncancel}>Close</button>
    </div>
  {:else}
    <h3>Deleted</h3>
    <ul>
      {#if plan.worktrees.length > 0}
        <li>
          {plural(plan.worktrees.length, 'worktree')} (no uncommitted work was found)
          {#each plan.worktrees.filter((w) => w.ignored.length > 0) as w (w.repo_id)}
            <div class="muted">
              {w.repo_id}: also deletes ignored files —
              <span class="mono">{w.ignored.slice(0, 5).join(', ')}{w.ignored.length > 5 ? ', …' : ''}</span>
            </div>
          {/each}
        </li>
      {/if}
      <li>{plural(plan.findings, 'finding')}, the handoff and the terminal logs</li>
      <li>{plural(plan.sessions, 'session')} and {plural(plan.runs, 'run')} from the history</li>
    </ul>
    <h3>Kept</h3>
    <ul>
      {#each plan.branches as b (b.repo_id)}
        <li>Branch <span class="mono">{b.branch}</span> in {b.repo_id}, with all its commits</li>
      {/each}
      <li>The agents' own conversation history</li>
    </ul>
    <p class="muted">This cannot be undone. Task ID {taskId} becomes free to use again.</p>
    <label>
      Type <strong class="mono">{taskId}</strong> to confirm
      <input bind:value={typed} autocomplete="off" />
    </label>
    <div class="row">
      <button
        class="danger"
        disabled={busy || typed.trim() !== String(taskId)}
        onclick={confirmDelete}
      >
        {busy ? 'Deleting…' : 'Delete task'}
      </button>
      <button disabled={busy} onclick={oncancel}>Cancel</button>
    </div>
  {/if}
</div>

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    background: rgb(0 0 0 / 45%);
    z-index: 10;
  }

  .modal {
    position: fixed;
    top: 50%;
    left: 50%;
    transform: translate(-50%, -50%);
    width: min(560px, calc(100vw - 32px));
    max-height: calc(100vh - 64px);
    overflow: auto;
    z-index: 11;
    margin: 0;
  }

  h3 {
    font-size: 14px;
    margin: 12px 0 4px;
  }

  ul {
    margin: 4px 0 8px;
    padding-left: 20px;
  }

  label {
    margin: 12px 0;
  }
</style>
