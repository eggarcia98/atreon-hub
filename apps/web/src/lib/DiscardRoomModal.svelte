<script lang="ts">
  // Confirmation for discarding a pre-room: lists every change and commit
  // the discard deletes, or why it cannot yet.
  import { onMount } from 'svelte';
  import { api, errorMessage, type DiscardPlan } from './api';

  let {
    roomId,
    ondiscarded,
    oncancel,
  }: { roomId: number; ondiscarded: () => void; oncancel: () => void } = $props();

  let plan = $state<DiscardPlan | null>(null);
  let error = $state('');
  let busy = $state(false);
  const losses = $derived(plan ? plan.worktrees.filter((w) => w.losses.length || w.ignored.length) : []);

  async function load() {
    error = '';
    try {
      plan = await api.discardPlan(roomId);
    } catch (e) {
      error = errorMessage(e);
    }
  }

  async function discard() {
    busy = true;
    error = '';
    try {
      await api.discardRoom(roomId, plan?.active_runs ?? false);
      ondiscarded();
    } catch (e) {
      error = errorMessage(e);
      busy = false;
      await load();
    }
  }

  onMount(load);
</script>

<div class="backdrop" role="presentation" onclick={oncancel}></div>
<div class="modal" role="dialog" aria-modal="true" aria-labelledby="discard-title">
  <h2 id="discard-title">Discard pre-room {roomId}{plan ? `: ${plan.title}` : ''}</h2>
  {#if error}<p class="error">{error}</p>{/if}

  {#if !plan}
    <p class="muted">Checking the pre-room…</p>
  {:else if plan.blocked}
    <p class="error">This pre-room cannot be discarded yet:</p>
    <ul class="error">
      {#each plan.blockers as b, i (i)}<li>{b}</li>{/each}
    </ul>
    <p class="muted">Nothing was changed. Resolve these, then try again.</p>
    <div class="row">
      <button onclick={load}>Check again</button>
      <button onclick={oncancel}>Close</button>
    </div>
  {:else}
    {#if plan.active_runs}
      <p class="warn-note">The pre-room's agent or console is still running. It is stopped first.</p>
    {/if}
    {#if losses.length}
      <p>Discarding deletes this work for good:</p>
      {#each losses as w (w.repo_id)}
        <h3>{w.repo_id}</h3>
        <ul>
          {#each w.losses as line, i (i)}<li class="mono">{line}</li>{/each}
          {#if w.ignored.length}
            <li class="muted">
              Ignored files: <span class="mono">{w.ignored.slice(0, 5).join(', ')}{w.ignored.length > 5 ? ', …' : ''}</span>
            </li>
          {/if}
        </ul>
      {/each}
    {:else}
      <p>Its worktrees have no changes: nothing is lost.</p>
    {/if}
    <p class="muted">
      The worktrees, the proposal and the terminal logs are deleted. Branches in the repositories
      and the agents' own conversation history are kept.
    </p>
    <div class="row">
      <button class="danger" disabled={busy} onclick={discard}>
        {busy ? 'Discarding…' : plan.active_runs ? 'Stop and discard' : 'Discard pre-room'}
      </button>
      <button disabled={busy} onclick={oncancel}>Cancel</button>
    </div>
  {/if}
</div>

<style>
  .warn-note {
    color: var(--warn, inherit);
  }

  .modal {
    width: min(560px, calc(100vw - 32px));
  }

  h3 {
    font-size: var(--fs-base);
    margin: 12px 0 4px;
  }

  ul {
    margin: 4px 0 8px;
    padding-left: 20px;
    max-height: 30vh;
    overflow: auto;
  }
</style>
