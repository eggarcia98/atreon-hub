<script lang="ts">
  // Agents at a glance: which are installed and signed in, their
  // orchestrators and subagents, and the global skills each one can see.
  import { onMount } from 'svelte';
  import { AGENT_LABELS, AGENTS, INSTALLERS, api, errorMessage, type Skills, type Tool } from '../lib/api';
  import AddSkillModal from '../lib/AddSkillModal.svelte';
  import DeleteSkillModal from '../lib/DeleteSkillModal.svelte';
  import InstallModal from '../lib/InstallModal.svelte';
  import SignInModal from '../lib/SignInModal.svelte';
  import SubagentsPanel from '../lib/SubagentsPanel.svelte';
  import AgentIcon from '../lib/AgentIcon.svelte';
  import Icon from '../lib/Icon.svelte';

  let tools = $state<Tool[]>([]);
  let skills = $state<Skills>({ roots: [], skills: [] });
  let error = $state('');
  let loading = $state(true);
  let filter = $state('');
  // Agent cards whose details (program, skill folders) are shown.
  let details = $state<Record<string, boolean>>({});
  let adding = $state(false);
  let editing = $state<string | null>(null);
  let deleting = $state<string | null>(null);
  let signingIn = $state<string | null>(null);
  let installing = $state<string | null>(null);
  // The second panel's tab, remembered between visits.
  let tab = $state<'subagents' | 'skills'>(
    localStorage.getItem('atreon.agents.tab') === 'skills' ? 'skills' : 'subagents',
  );
  function showTab(next: 'subagents' | 'skills') {
    tab = next;
    localStorage.setItem('atreon.agents.tab', next);
  }

  const agents = $derived(
    AGENTS.map((name) => tools.find((t) => t.name === name)).filter((t): t is Tool => !!t),
  );

  const shown = $derived.by(() => {
    const q = filter.trim().toLowerCase();
    if (!q) return skills.skills;
    return skills.skills.filter(
      (s) => s.name.toLowerCase().includes(q) || (s.description ?? '').toLowerCase().includes(q),
    );
  });

  async function load() {
    loading = true;
    error = '';
    try {
      [tools, skills] = await Promise.all([api.tools(), api.skills()]);
    } catch (e) {
      error = errorMessage(e);
    } finally {
      loading = false;
    }
  }

  onMount(load);
</script>

<div class="page">
  <div class="page-head">
    <div>
      <h1>Agents</h1>
      <p>The coding agents installed for the service user, their subagents and the skills they share.</p>
    </div>
    <div class="actions">
      <button disabled={loading} onclick={load}>
        <Icon name="refresh" size={14} />{loading ? 'Checking…' : 'Check again'}
      </button>
    </div>
  </div>
  {#if error}<p class="notice bad">{error}</p>{/if}

  <div class="panel">
    <ul class="agents">
      {#each agents as t (t.name)}
        <li>
          <div class="agent">
            <AgentIcon tool={t.name} dim={!t.available} size={24} />
            <div class="who">
              <strong>{AGENT_LABELS[t.name]}</strong>
              <span class="version">
                {#if t.available}
                  <span class="mono">{t.version ?? 'Unknown version'}</span>
                  {#if !t.tested}
                    <span class="untested" title={t.problem ?? 'This version has not been verified with Atreon'}>
                      <Icon name="alert" size={13} label="Version not verified" />
                    </span>
                  {/if}
                {:else}
                  Not installed
                {/if}
              </span>
            </div>
            <div class="status">
              {#if t.available && t.credentials_found === true}
                <span class="signed" title="Signed in"><Icon name="check-circle" size={16} label="Signed in" /></span>
              {:else if t.available && t.credentials_found === false}
                <span class="unsigned"><span class="dot" aria-hidden="true"></span>Not signed in</span>
              {/if}
            </div>
            <div class="row-actions">
              {#if t.available}
                <button
                  class={t.credentials_found === false ? 'primary small' : 'ghost small'}
                  onclick={() => (signingIn = t.name)}
                >
                  {t.credentials_found === true ? 'Sign in again' : 'Sign in'}
                </button>
              {:else if INSTALLERS[t.name]}
                <button class="primary small" onclick={() => (installing = t.name)}>
                  <Icon name="download" size={14} />Install
                </button>
              {/if}
              <button
                class="icon"
                aria-expanded={!!details[t.name]}
                aria-label="Details for {AGENT_LABELS[t.name]}"
                title={details[t.name] ? 'Hide details' : 'Details'}
                onclick={() => (details[t.name] = !details[t.name])}
              >
                <Icon name={details[t.name] ? 'chevron-down' : 'chevron-right'} />
              </button>
            </div>
          </div>
          {#if details[t.name]}
            <dl class="details">
              {#if t.problem}
                <dt>Note</dt>
                <dd>{t.problem}</dd>
              {/if}
              {#if t.program}
                <dt>Program</dt>
                <dd class="mono">{t.program}</dd>
              {/if}
              <dt>Skill folders</dt>
              <dd>
                {#each skills.roots.filter((r) => r.tools.includes(t.name)) as r (r.path)}
                  <div class="mono" class:muted={!r.exists}>{r.path}{r.exists ? '' : ' (not created yet)'}</div>
                {/each}
              </dd>
            </dl>
          {/if}
        </li>
      {/each}
    </ul>
  </div>

  <div class="panel">
    <div class="tabs" role="tablist" aria-label="Agent configuration">
      <button role="tab" aria-selected={tab === 'subagents'} class:on={tab === 'subagents'} onclick={() => showTab('subagents')}>
        Subagents
      </button>
      <button role="tab" aria-selected={tab === 'skills'} class:on={tab === 'skills'} onclick={() => showTab('skills')}>
        Skills
      </button>
    </div>
    {#if tab === 'subagents'}
      <div class="panel-head">
        <div>
          <p class="muted small">
            Each agent's orchestrator and the subagents it may delegate to. Turn either off and nothing is lost.
          </p>
        </div>
      </div>
      <SubagentsPanel {tools} />
    {:else}
    <div class="panel-head">
      <div>
        <p class="muted small">Global skills in the service user's home, and the agents that read each one.</p>
      </div>
      <div class="tools">
        <label class="filter">
          <Icon name="search" size={14} />
          <input bind:value={filter} placeholder="Filter skills" aria-label="Filter skills" />
        </label>
        <button class="small" onclick={() => (adding = true)}><Icon name="plus" size={14} />Add skill</button>
      </div>
    </div>
    {#if skills.skills.length === 0}
      <p class="panel-body muted">{loading ? 'Loading…' : 'No skills yet. Add one to share instructions with every agent that reads it.'}</p>
    {:else}
      <!-- svelte-ignore a11y_no_noninteractive_tabindex (keyboard scrolling) -->
      <div class="table-scroll" role="region" aria-label="Skills table" tabindex="0">
        <table class="stack">
          <thead>
            <tr><th>Name</th><th>Agents</th><th>Description</th><th>Location</th><th></th></tr>
          </thead>
          <tbody>
            {#each shown as s (s.name)}
              <tr>
                <td class="name">{s.name}</td>
                <td class="icons">
                  {#each s.tools as tool (tool)}<AgentIcon {tool} size={16} />{/each}
                </td>
                <td class="desc full">
                  {s.description ?? ''}
                  {#each s.problems as p, i (i)}<div class="warn-text small">{p}</div>{/each}
                </td>
                <td class="mono where full">
                  {#each s.locations as l (l)}<div>{l}</div>{/each}
                </td>
                <td class="actions end">
                  <button class="icon" title="Edit {s.name}" aria-label="Edit {s.name}" onclick={() => (editing = s.name)}>
                    <Icon name="pencil" />
                  </button>
                  <button class="icon danger" title="Delete {s.name}" aria-label="Delete {s.name}" onclick={() => (deleting = s.name)}>
                    <Icon name="trash" />
                  </button>
                </td>
              </tr>
            {:else}
              <tr><td colspan="5" class="muted">No skill matches.</td></tr>
            {/each}
          </tbody>
        </table>
      </div>
    {/if}
    {/if}
  </div>
</div>

{#if adding || editing}
  <AddSkillModal
    {tools}
    editName={editing ?? undefined}
    oncancel={() => {
      adding = false;
      editing = null;
    }}
    onadded={() => {
      adding = false;
      editing = null;
      void load();
    }}
  />
{/if}

{#if installing}
  <InstallModal
    tool={installing}
    onclose={() => {
      installing = null;
      void load();
    }}
  />
{/if}

{#if signingIn}
  <SignInModal
    tool={signingIn}
    onclose={() => {
      signingIn = null;
      void load();
    }}
  />
{/if}

{#if deleting}
  <DeleteSkillModal
    name={deleting}
    oncancel={() => (deleting = null)}
    ondeleted={() => {
      deleting = null;
      void load();
    }}
  />
{/if}

<style>
  .tabs {
    display: flex;
    gap: 2px;
    padding: 0 12px;
    border-bottom: 1px solid var(--line);
  }

  .tabs button {
    height: 40px;
    padding: 0 12px;
    margin-bottom: -1px;
    border: none;
    border-bottom: 2px solid transparent;
    border-radius: 0;
    background: transparent;
    box-shadow: none;
    color: var(--ink-3);
    font-weight: 500;
  }

  .tabs button:hover {
    color: var(--ink);
    background: transparent;
  }

  .tabs button.on {
    color: var(--ink);
    border-bottom-color: var(--accent);
  }

  .tabs + .panel-head {
    padding-top: 12px;
  }

  .agents {
    list-style: none;
    margin: 0;
    padding: 0;
  }

  .agents li + li {
    border-top: 1px solid var(--line);
  }

  .agent {
    display: grid;
    grid-template-columns: 24px minmax(0, 1fr) auto auto;
    align-items: center;
    gap: 14px;
    padding: 14px 14px 14px 18px;
  }

  .who {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .version {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    color: var(--ink-3);
    font-size: var(--fs-sm);
  }

  .version .mono {
    font-size: var(--fs-xs);
  }

  .untested {
    color: var(--warn);
    display: inline-flex;
  }

  .signed {
    color: var(--ok);
    display: inline-flex;
  }

  .unsigned {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: var(--fs-sm);
    color: var(--warn);
  }

  .dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--warn-dot);
  }

  .row-actions {
    display: flex;
    align-items: center;
    gap: 4px;
  }

  .details {
    display: grid;
    grid-template-columns: 110px minmax(0, 1fr);
    gap: 6px 16px;
    margin: 0 18px 16px 56px;
    padding: 12px 14px;
    border-radius: var(--r-md);
    background: var(--sunken);
    font-size: var(--fs-sm);
  }

  dt {
    color: var(--ink-3);
  }

  dd {
    margin: 0;
    overflow-wrap: anywhere;
    color: var(--ink-2);
  }

  .tools {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    align-items: center;
    min-width: 0;
    max-width: 100%;
  }

  .filter {
    flex-direction: row;
    min-width: 0;
    max-width: 100%;
    align-items: center;
    gap: 6px;
    height: 26px;
    padding: 0 8px;
    border: 1px solid var(--line-strong);
    border-radius: var(--r-sm);
    color: var(--ink-3);
    background: var(--surface);
  }

  .filter:focus-within {
    border-color: var(--accent);
  }

  .filter input {
    border: none;
    height: 24px;
    padding: 0;
    width: 150px;
    min-width: 0;
    box-shadow: none;
  }

  td {
    vertical-align: middle;
  }

  /* Phone: the actions go under the agent's name, the details full width,
     and the skill filter takes the whole line. */
  :global(html.phone) {
    .agent {
      grid-template-columns: 24px minmax(0, 1fr) auto;
      gap: 6px 12px;
      padding: 12px 12px 12px 14px;
    }

    .row-actions {
      grid-column: 2 / -1;
      flex-wrap: wrap;
    }

    .details {
      grid-template-columns: minmax(0, 1fr);
      gap: 2px;
      margin: 0 12px 12px;
    }

    dd + dt {
      margin-top: 8px;
    }

    .tools,
    .filter {
      width: 100%;
    }

    .filter {
      height: 44px;
    }

    .filter input {
      flex: 1;
      width: auto;
      min-height: 0;
      height: 40px;
    }
  }

  .name {
    font-weight: 500;
  }

  .icons {
    white-space: nowrap;
  }

  .icons :global(.icon) {
    margin-right: 6px;
  }

  .desc {
    color: var(--ink-2);
    max-width: 440px;
  }

  .where {
    font-size: var(--fs-xs);
    color: var(--ink-3);
  }

  .actions {
    white-space: nowrap;
    text-align: right;
    padding-top: 4px;
    padding-bottom: 4px;
  }
</style>
