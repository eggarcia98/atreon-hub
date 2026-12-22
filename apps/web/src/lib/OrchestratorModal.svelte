<script lang="ts">
  // Edits the orchestrator of one agent: the instructions its main
  // conversation always loads, which say when to delegate to a subagent.
  // Saving keeps the switch as it is; while it is off only the text is kept.
  import { AGENT_LABELS, api, errorMessage, type AgentConfig } from './api';
  import AgentIcon from './AgentIcon.svelte';

  let {
    agent,
    suggested,
    onsaved,
    oncancel,
  }: { agent: AgentConfig; suggested: string; onsaved: () => void; oncancel: () => void } = $props();

  // svelte-ignore state_referenced_locally
  let text = $state(agent.orchestrator.instructions);
  let error = $state('');
  let busy = $state(false);
  const isSuggested = $derived(text.trim() === suggested.trim());

  async function save() {
    busy = true;
    error = '';
    try {
      await api.setOrchestrator(agent.tool, agent.orchestrator.enabled, isSuggested ? null : text);
      onsaved();
    } catch (e) {
      error = errorMessage(e);
    } finally {
      busy = false;
    }
  }
</script>

<svelte:window onkeydown={(e) => e.key === 'Escape' && !busy && oncancel()} />

<div class="backdrop" role="presentation" onclick={oncancel}></div>
<div class="modal" role="dialog" aria-modal="true" aria-labelledby="orchestrator-title">
  <h2 id="orchestrator-title">
    <AgentIcon tool={agent.tool} size={18} />
    {AGENT_LABELS[agent.tool]} orchestrator
  </h2>
  <p class="muted small lead">
    The main conversation always reads these instructions. Keep them short: they are sent with every
    request. They should say when to work alone and when to delegate.
  </p>
  {#if error}<p class="error">{error}</p>{/if}
  <label>
    <span class="label-row">
      Instructions
      {#if !isSuggested}
        <button type="button" class="link" onclick={() => (text = suggested)}>Use the suggested text</button>
      {:else}
        <span class="badge">Suggested text</span>
      {/if}
    </span>
    <textarea class="mono" bind:value={text} rows="18"></textarea>
  </label>
  <p class="muted small">
    {#if agent.orchestrator.enabled}
      Saved to <span class="mono">{agent.orchestrator.location}</span>{agent.tool === 'claude-code'
        ? ', a file of its own.'
        : ', in a marked block. Text outside the block is never changed.'}
    {:else}
      The orchestrator is off: the text is kept and written to
      <span class="mono">{agent.orchestrator.location}</span> when you turn it on.
    {/if}
  </p>
  <div class="row">
    <button class="primary" disabled={busy || !text.trim()} onclick={save}>{busy ? 'Saving…' : 'Save'}</button>
    <button disabled={busy} onclick={oncancel}>Cancel</button>
  </div>
</div>

<style>
  .modal {
    --modal-width: 720px;
  }

  h2 {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .lead {
    margin: -4px 0 12px;
  }

  label {
    margin-bottom: 10px;
  }

  .label-row {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  textarea.mono {
    font-size: var(--fs-sm);
    line-height: 1.5;
  }
</style>
