<script lang="ts">
  // The task's console: a manual shell in one task worktree, shown beside
  // the agent. A task has at most one; any client that opens the pane
  // attaches to the running one. Type `exit` to end it.
  import { api, errorMessage, newIdempotencyKey, type Task } from './api';
  import TerminalView from './TerminalView.svelte';

  let {
    task,
    anchor: initialAnchor,
    onchange,
  }: { task: Task; anchor: string; onchange: () => Promise<void> } = $props();

  // svelte-ignore state_referenced_locally
  let runId = $state<string | null>(task.active_console);
  // svelte-ignore state_referenced_locally
  let anchor = $state(initialAnchor);
  let busy = $state(false);
  let error = $state('');
  let ended = $state(false);

  // Follow a console opened or ended elsewhere (another client).
  $effect(() => {
    if (task.active_console && task.active_console !== runId) {
      runId = task.active_console;
      ended = false;
    }
  });

  async function openConsole() {
    busy = true;
    error = '';
    try {
      const run = await api.openConsole(task.id, anchor, newIdempotencyKey());
      runId = run.id;
      ended = false;
    } catch (e) {
      error = errorMessage(e);
    } finally {
      busy = false;
      await onchange();
    }
  }

  async function exited() {
    ended = true;
    await onchange();
  }
</script>

{#if runId && !ended}
  {#key runId}
    <TerminalView runId={runId} onexit={exited} autofocus={false} label="Console" />
  {/key}
{:else}
  <div class="idle">
    <strong>Console</strong>
    {#if task.state !== 'ready'}
      <span class="muted">Available while the task is ready.</span>
    {:else}
      <span class="muted">{ended ? 'The console ended.' : 'A shell beside the agent.'}</span>
      <select bind:value={anchor} aria-label="Console worktree">
        {#each task.members as m (m.repo_id)}<option value={m.repo_id}>{m.repo_id}</option>{/each}
      </select>
      <button disabled={busy || !anchor} onclick={openConsole}>
        {busy ? 'Opening…' : ended ? 'Open a new console' : 'Open console'}
      </button>
    {/if}
    {#if error}<span class="error">{error}</span>{/if}
  </div>
{/if}

<style>
  .idle {
    height: 100%;
    display: flex;
    align-items: center;
    gap: 10px;
    flex-wrap: wrap;
    padding: 8px 12px;
    border: 1px dashed var(--border);
    border-radius: 6px;
  }
</style>
