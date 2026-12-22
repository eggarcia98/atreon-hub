<script lang="ts">
  // Adds or edits a subagent of one agent. The hub writes the agent's own
  // file format; other fields already in an edited file are kept. An
  // existing subagent is never replaced.
  import { onMount } from 'svelte';
  import { AGENT_LABELS, api, errorMessage, type AgentConfig, type SubagentDetail } from './api';
  import AgentIcon from './AgentIcon.svelte';
  import { MODELS, findModel } from './agentModels';

  let {
    agent,
    editName,
    onsaved,
    oncancel,
  }: { agent: AgentConfig; editName?: string; onsaved: () => void; oncancel: () => void } = $props();

  // One model version per subagent, chosen from the list. A new subagent
  // starts on the first model; an alias in a file opens on its version.
  const models = $derived(MODELS[agent.tool] ?? []);

  let detail = $state<SubagentDetail | null>(null);
  let name = $state('');
  let description = $state('');
  let model = $state('');
  let effort = $state('');
  let error = $state('');
  let busy = $state(false);

  function toName(raw: string): string {
    return raw
      .toLowerCase()
      .normalize('NFD')
      .replace(/[̀-ͯ]/g, '')
      .replace(/[^a-z0-9]+/g, '-')
      .replace(/^-+/, '')
      .slice(0, 64);
  }
  const finalName = $derived(name.replace(/-+$/, ''));
  const validName = $derived(/^[a-z0-9]+(-[a-z0-9]+)*$/.test(finalName));
  const ext = $derived(agent.tool === 'codex' ? 'toml' : 'md');

  const template = `# Role

You are a subagent. You cannot start other subagents: do the work yourself.
Your final message is all the main conversation receives: keep it short and
structured, and cite paths instead of pasting files.

## Objective
- What this subagent owns.

## Method
1. How it investigates and acts.
2. What it must not change.

## Deliverable
- What it reports back.
`;
  let instructions = $state(template);

  onMount(async () => {
    if (!editName) {
      model = models[0]?.id ?? '';
      return;
    }
    try {
      const d = await api.subagent(agent.tool, editName);
      detail = d;
      name = d.name;
      description = d.description ?? '';
      model = findModel(agent.tool, d.model)?.id ?? d.model ?? models[0]?.id ?? '';
      effort = d.effort ?? '';
      instructions = d.instructions;
    } catch (e) {
      error = errorMessage(e);
    }
  });

  async function save() {
    busy = true;
    error = '';
    const input = { description: description.trim(), model: model.trim(), effort: effort.trim(), instructions };
    try {
      if (detail) await api.updateSubagent(agent.tool, detail.name, input, detail.version);
      else await api.createSubagent(agent.tool, finalName, input);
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
<div class="modal" role="dialog" aria-modal="true" aria-labelledby="subagent-title">
  <h2 id="subagent-title">
    <AgentIcon tool={agent.tool} size={18} />
    {editName ? `Edit ${editName}` : `New ${AGENT_LABELS[agent.tool]} subagent`}
  </h2>
  {#if error}<p class="error">{error}</p>{/if}
  {#if editName && !detail && !error}<p class="muted">Loading…</p>{/if}

  {#if !editName || detail}
    <div class="form">
      {#if !editName}
        <label>
          Name
          <input
            class="mono"
            value={name}
            oninput={(e) => {
              name = toName(e.currentTarget.value);
              e.currentTarget.value = name;
            }}
            placeholder="code-reviewer"
            maxlength="64"
            autocomplete="off"
          />
        </label>
      {/if}
      <label>
        Description
        <textarea
          bind:value={description}
          rows="2"
          maxlength="1024"
          placeholder="When the main conversation should delegate to it, and when not. The agent decides from this text alone."
          onkeydown={(e) => e.key === 'Enter' && e.preventDefault()}
        ></textarea>
      </label>
      <div class="pair">
        <label>
          Model
          <select bind:value={model}>
            {#each models as m (m.id)}<option value={m.id}>{m.label}</option>{/each}
            {#if model && !findModel(agent.tool, model)}<option value={model}>{model}</option>{/if}
          </select>
        </label>
        <label>
          {agent.efforts.length > 0 ? 'Reasoning effort' : 'Variant'}
          {#if agent.efforts.length > 0}
            <select bind:value={effort}>
              <option value="">Default</option>
              {#each agent.efforts as level (level)}<option value={level}>{level}</option>{/each}
            </select>
          {:else}
            <input class="mono" bind:value={effort} placeholder="Default" maxlength="32" autocomplete="off" />
          {/if}
        </label>
      </div>
      <label>
        Instructions
        <textarea class="mono" bind:value={instructions} rows="14"></textarea>
      </label>
      {#if detail}
        <p class="muted small">
          Saved in <span class="mono">{detail.location}</span>. Other fields in the file are kept.
        </p>
      {:else if validName}
        <p class="muted small">
          Saved as <span class="mono">{agent.agents_dir}/{finalName}.{ext}</span>, turned on.
        </p>
      {/if}
    </div>
  {/if}

  <div class="row">
    <button
      class="primary"
      disabled={busy ||
        (editName ? !detail : !validName) ||
        !description.trim() ||
        !instructions.trim()}
      onclick={save}
    >
      {#if editName}{busy ? 'Saving…' : 'Save'}{:else}{busy ? 'Adding…' : 'Add subagent'}{/if}
    </button>
    <button disabled={busy} onclick={oncancel}>Cancel</button>
  </div>
</div>

<style>
  .modal {
    --modal-width: 680px;
  }

  h2 {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .form {
    display: flex;
    flex-direction: column;
    gap: 12px;
    margin-bottom: 16px;
  }

  .pair {
    display: grid;
    grid-template-columns: minmax(0, 1.6fr) minmax(0, 1fr);
    gap: 12px;
  }


  textarea.mono {
    font-size: var(--fs-sm);
    line-height: 1.5;
  }

  :global(html.phone) .pair {
    grid-template-columns: minmax(0, 1fr);
  }
</style>
