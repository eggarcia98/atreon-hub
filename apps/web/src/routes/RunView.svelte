<script lang="ts">
  import { onMount } from 'svelte';
  import { api, errorMessage, type Run } from '../lib/api';
  import StateBadge from '../lib/StateBadge.svelte';
  import TerminalView from '../lib/TerminalView.svelte';

  let { id }: { id: string } = $props();

  let run = $state<Run | null>(null);
  let error = $state('');
  let stopping = $state(false);

  async function load() {
    try {
      run = await api.run(id);
    } catch (e) {
      error = errorMessage(e);
    }
  }

  async function stop() {
    if (!confirm('Stop this run? The program and its child processes will be ended.')) return;
    stopping = true;
    error = '';
    try {
      run = await api.stopRun(id);
    } catch (e) {
      error = errorMessage(e);
    } finally {
      stopping = false;
    }
  }

  onMount(load);
</script>

{#if run}
  <div class="bar">
    <a href="#/tasks/{run.task_id}">← Task {run.task_id}</a>
    <StateBadge state={run.state} />
    {#if run.session_run}
      <span
        class="badge {run.session_run > 1 ? 'warn' : 'ok'}"
        title="Session {run.session_id}"
        >{run.tool ?? ''} · {run.session_run > 1
          ? `continued session (run ${run.session_run})`
          : 'new session'}</span
      >
    {/if}
    <span class="mono muted cwd">{run.cwd}</span>
    {#if run.state === 'running' || run.state === 'starting'}
      <button class="danger" disabled={stopping} onclick={stop}>
        {stopping ? 'Stopping…' : 'Stop'}
      </button>
    {/if}
  </div>
  {#if error}<p class="error">{error}</p>{/if}
  {#if run.state === 'interrupted'}
    <p class="error">
      {run.error ?? 'This run was interrupted.'} Its process no longer exists; start a new one from the
      task.
    </p>
  {:else}
    <TerminalView runId={id} onexit={load} />
  {/if}
{:else if error}
  <p class="error">{error}</p>
{:else}
  <p class="muted">Loading…</p>
{/if}

<style>
  .bar {
    display: flex;
    align-items: center;
    gap: 12px;
    margin-bottom: 12px;
  }

  .cwd {
    flex: 1;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
</style>
