<script lang="ts">
  // Subagents and the orchestrator of each agent, one agent at a time. The
  // orchestrator is the main conversation's standing instructions; the
  // subagents are the specialists it may delegate to. Both can be turned
  // off without losing anything: an orchestrator keeps its text, and a
  // subagent's file is kept by the hub until it is turned on again.
  import { onMount } from 'svelte';
  import { AGENT_LABELS, AGENTS, api, errorMessage, type AgentsConfig, type Subagent, type Tool } from './api';
  import { ask } from './confirm.svelte';
  import AgentIcon from './AgentIcon.svelte';
  import Icon from './Icon.svelte';
  import OrchestratorModal from './OrchestratorModal.svelte';
  import SubagentModal from './SubagentModal.svelte';
  import Switch from './Switch.svelte';
  import { modelLabel, subagentColor } from './agentModels';

  let { tools }: { tools: Tool[] } = $props();

  const DEFAULT_NAMES = ['planner', 'implementer', 'verifier'];

  let config = $state<AgentsConfig | null>(null);
  let error = $state('');
  let notice = $state('');
  let selected = $state<string>(localStorage.getItem('atreon.subagents.agent') ?? 'claude-code');
  let adding = $state(false);
  let editing = $state<string | null>(null);
  let editingOrchestrator = $state(false);
  // Switches waiting for the server, by key.
  let saving = $state<Record<string, boolean>>({});

  const agent = $derived(config?.agents.find((a) => a.tool === selected) ?? config?.agents[0]);
  const missingDefaults = $derived(
    agent ? DEFAULT_NAMES.filter((n) => !agent.subagents.some((s) => s.name === n)) : [],
  );
  const installed = (tool: string) => !!tools.find((t) => t.name === tool)?.available;

  async function load() {
    error = '';
    try {
      config = await api.agentsConfig();
    } catch (e) {
      error = errorMessage(e);
    }
  }

  onMount(load);

  function choose(tool: string) {
    selected = tool;
    notice = '';
    localStorage.setItem('atreon.subagents.agent', tool);
  }

  async function withSaving(key: string, f: () => Promise<void>) {
    saving[key] = true;
    error = '';
    notice = '';
    try {
      await f();
    } catch (e) {
      error = errorMessage(e);
    } finally {
      saving[key] = false;
    }
  }

  function toggleOrchestrator(next: boolean) {
    if (!agent) return;
    const tool = agent.tool;
    void withSaving(`o:${tool}`, async () => {
      config = await api.setOrchestrator(tool, next);
    });
  }

  function toggleSubagent(s: Subagent, next: boolean) {
    if (!agent) return;
    const tool = agent.tool;
    void withSaving(`s:${tool}:${s.name}`, async () => {
      await api.setSubagentEnabled(tool, s.name, next);
      await load();
    });
  }

  async function remove(s: Subagent) {
    if (!agent) return;
    const tool = agent.tool;
    const ok = await ask(
      `Delete the subagent ${s.name}? Its file ${s.location} is deleted. This cannot be undone.`,
      { confirmLabel: 'Delete subagent', danger: true },
    );
    if (!ok) return;
    await withSaving(`s:${tool}:${s.name}`, async () => {
      const d = await api.subagent(tool, s.name);
      await api.deleteSubagent(tool, s.name, d.version);
      await load();
    });
  }

  function restoreDefaults() {
    if (!agent) return;
    const tool = agent.tool;
    void withSaving(`d:${tool}`, async () => {
      const r = await api.installDefaultSubagents(tool);
      await load();
      notice =
        r.installed.length > 0
          ? `Added ${r.installed.length} default subagent${r.installed.length === 1 ? '' : 's'}.`
          : 'Every default subagent is already there.';
    });
  }



</script>

<div class="wrap">
  <div class="agent-tabs" role="tablist" aria-label="Agent">
    {#each AGENTS as tool (tool)}
      {@const cfg = config?.agents.find((a) => a.tool === tool)}
      {@const on = cfg?.subagents.filter((s) => s.enabled).length ?? 0}
      <button
        role="tab"
        aria-selected={agent?.tool === tool}
        class="agent-tab"
        class:on={agent?.tool === tool}
        onclick={() => choose(tool)}
      >
        <AgentIcon {tool} size={16} dim={!installed(tool)} />
        <span>{AGENT_LABELS[tool]}</span>
        {#if cfg}<span class="count" title="{on} subagents on">{on}</span>{/if}
      </button>
    {/each}
  </div>

  {#if error}<p class="notice bad">{error}</p>{/if}
  {#if notice}<p class="notice">{notice}</p>{/if}
  {#if !config && !error}<p class="muted pad">Loading…</p>{/if}

  {#if agent}
    {#if !installed(agent.tool)}
      <p class="muted small pad">
        {AGENT_LABELS[agent.tool]} is not installed. Its subagents and orchestrator are kept ready for when it is.
      </p>
    {/if}

    <section class="orchestrator" class:off={!agent.orchestrator.enabled} aria-labelledby="orch-title">
      <div class="orch-main">
        <div class="orch-text">
          <h3 id="orch-title">
            Orchestrator
            {#if agent.orchestrator.enabled}
              <span class="badge ok">On</span>
            {:else}
              <span class="badge">Off</span>
            {/if}
            {#if !agent.orchestrator.default_text}<span class="badge">Custom text</span>{/if}
          </h3>
          <p class="muted small">
            Standing instructions for the main conversation: simple tasks stay in the main chat, and it
            delegates to a subagent only when that saves context or cost.
          </p>
          <p class="mono where">{agent.orchestrator.location}</p>
          {#each agent.orchestrator.problems as p, i (i)}<p class="warn-text small">{p}</p>{/each}
        </div>
        <div class="orch-actions">
          <button class="small" onclick={() => (editingOrchestrator = true)}>
            <Icon name="pencil" size={13} />Edit
          </button>
          <Switch
            checked={agent.orchestrator.enabled}
            busy={!!saving[`o:${agent.tool}`]}
            label={agent.orchestrator.enabled ? 'Turn the orchestrator off' : 'Turn the orchestrator on'}
            onchange={toggleOrchestrator}
          />
        </div>
      </div>
    </section>

    <div class="sub-head">
      <div>
        <h3>Subagents</h3>
        <p class="muted small">
          Read from <span class="mono">{agent.agents_dir}</span>. Subagents cannot start other subagents.
        </p>
      </div>
      <div class="sub-actions">
        {#if missingDefaults.length > 0}
          <button
            class="ghost small"
            disabled={!!saving[`d:${agent.tool}`]}
            title="Add {missingDefaults.join(', ')}"
            onclick={restoreDefaults}
          >
            <Icon name="refresh" size={13} />Restore defaults
          </button>
        {/if}
        <button class="small" onclick={() => (adding = true)}><Icon name="plus" size={14} />Add subagent</button>
      </div>
    </div>

    {#if agent.subagents.length === 0}
      <p class="muted pad">No subagents. The main conversation does all the work.</p>
    {:else}
      <!-- svelte-ignore a11y_no_noninteractive_tabindex (keyboard scrolling) -->
      <div class="table-scroll" role="region" aria-label="Subagents table" tabindex="0">
        <table class="stack">
          <thead>
            <tr><th class="sw">On</th><th>Name</th><th>Description</th><th>Model</th><th></th></tr>
          </thead>
          <tbody>
            {#each agent.subagents as s (s.name)}
              <tr class:disabled={!s.enabled}>
                <td class="sw">
                  <Switch
                    checked={s.enabled}
                    disabled={s.read_only}
                    busy={!!saving[`s:${agent.tool}:${s.name}`]}
                    label={s.enabled ? `Turn ${s.name} off` : `Turn ${s.name} on`}
                    onchange={(next) => toggleSubagent(s, next)}
                  />
                </td>
                <td class="name">
                  {#if subagentColor(s.color)}<span
                      class="dot"
                      style:background={subagentColor(s.color)}
                      aria-hidden="true"
                    ></span>{/if}{s.name}
                  {#if s.default}<span class="badge" title="Installed by Atreon Hub">Default</span>{/if}
                </td>
                <td class="desc full">
                  {s.description ?? ''}
                  {#each s.problems as p, i (i)}<div class="warn-text small">{p}</div>{/each}
                </td>
                <td class="model">
                  {modelLabel(agent.tool, s.model)}{#if s.effort}<span class="effort"> · {s.effort}</span>{/if}
                </td>
                <td class="actions end">
                  <button
                    class="icon"
                    title="Edit {s.name}"
                    aria-label="Edit {s.name}"
                    disabled={s.read_only}
                    onclick={() => (editing = s.name)}
                  >
                    <Icon name="pencil" />
                  </button>
                  <button
                    class="icon danger"
                    title="Delete {s.name}"
                    aria-label="Delete {s.name}"
                    disabled={!!saving[`s:${agent.tool}:${s.name}`]}
                    onclick={() => remove(s)}
                  >
                    <Icon name="trash" />
                  </button>
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
      <p class="muted small foot">
        Turning a subagent off moves its file, unchanged, to the hub's own folder, where no agent reads it.
        Turning it on puts it back.
      </p>
    {/if}
  {/if}
</div>

{#if agent && (adding || editing)}
  <SubagentModal
    {agent}
    editName={editing ?? undefined}
    oncancel={() => {
      adding = false;
      editing = null;
    }}
    onsaved={() => {
      adding = false;
      editing = null;
      void load();
    }}
  />
{/if}

{#if agent && editingOrchestrator && config}
  <OrchestratorModal
    {agent}
    suggested={config.default_orchestrators[agent.tool] ?? ''}
    oncancel={() => (editingOrchestrator = false)}
    onsaved={() => {
      editingOrchestrator = false;
      void load();
    }}
  />
{/if}

<style>
  .wrap {
    padding-bottom: 8px;
  }

  .pad {
    padding: 0 16px;
  }

  .agent-tabs {
    display: flex;
    gap: 4px;
    padding: 0 16px 12px;
    overflow-x: auto;
  }

  .agent-tab {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    height: 32px;
    padding: 0 12px;
    border-radius: var(--r-md);
    border-color: transparent;
    background: transparent;
    box-shadow: none;
    color: var(--ink-2);
    white-space: nowrap;
  }

  .agent-tab:hover {
    background: var(--chrome-hover);
    color: var(--ink);
  }

  .agent-tab.on {
    background: var(--accent-soft);
    border-color: var(--accent-line);
    color: var(--ink);
    font-weight: 500;
  }

  .count {
    min-width: 18px;
    padding: 0 5px;
    border-radius: 999px;
    background: var(--chrome);
    color: var(--ink-3);
    font-size: var(--fs-xs);
    font-weight: 500;
    text-align: center;
  }

  .agent-tab.on .count {
    background: var(--surface);
    color: var(--accent);
  }

  .notice {
    margin: 0 16px 12px;
  }

  .orchestrator {
    margin: 0 16px 16px;
    padding: 14px 16px;
    border: 1px solid var(--accent-line);
    border-radius: var(--r-md);
    background: var(--accent-soft);
  }

  .orchestrator.off {
    border-color: var(--line);
    background: var(--sunken);
  }

  .orch-main {
    display: flex;
    gap: 16px;
    align-items: flex-start;
    justify-content: space-between;
  }

  .orch-text {
    min-width: 0;
  }

  .orch-text p {
    margin: 4px 0 0;
  }

  h3 {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 0;
    font-size: var(--fs-base);
    font-weight: 600;
  }

  .where {
    font-size: var(--fs-xs);
    color: var(--ink-3);
    overflow-wrap: anywhere;
  }

  .orch-actions {
    display: flex;
    align-items: center;
    gap: 12px;
    flex: none;
  }

  .sub-head {
    display: flex;
    flex-wrap: wrap;
    gap: 12px;
    align-items: flex-end;
    justify-content: space-between;
    padding: 0 16px 8px;
  }

  .sub-head p {
    margin: 2px 0 0;
  }

  .sub-actions {
    display: flex;
    gap: 6px;
    align-items: center;
  }

  td {
    vertical-align: middle;
  }

  .sw {
    width: 52px;
  }

  tr.disabled .name,
  tr.disabled .desc,
  tr.disabled .model {
    color: var(--ink-3);
  }

  .name {
    font-weight: 500;
    white-space: nowrap;
  }

  .name .badge {
    margin-left: 6px;
  }

  .desc {
    color: var(--ink-2);
    max-width: 460px;
  }

  .dot {
    display: inline-block;
    width: 0.6em;
    height: 0.6em;
    border-radius: 50%;
    margin-right: 0.45em;
    vertical-align: 0.05em;
  }
  .model {
    font-size: var(--fs-xs);
    color: var(--ink-2);
    white-space: nowrap;
  }

  .actions {
    white-space: nowrap;
    text-align: right;
    padding-top: 4px;
    padding-bottom: 4px;
  }

  .foot {
    margin: 10px 16px 0;
  }

  /* Phone: the orchestrator's actions go under its text. */
  :global(html.phone) {
    .orch-main {
      flex-direction: column;
    }

    .orch-actions {
      width: 100%;
      justify-content: space-between;
    }

    .agent-tab {
      height: 40px;
    }

    .model {
      white-space: normal;
    }
  }
</style>
