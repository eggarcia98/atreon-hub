<script lang="ts">
  // Agents at a glance: which are installed and signed in, and the global
  // skills each one can see.
  import { onMount } from 'svelte';
  import { AGENT_LABELS, AGENTS, api, errorMessage, type Skills, type Tool } from '../lib/api';
  import AddSkillModal from '../lib/AddSkillModal.svelte';
  import DeleteSkillModal from '../lib/DeleteSkillModal.svelte';
  import SignInModal from '../lib/SignInModal.svelte';
  import AgentIcon from '../lib/AgentIcon.svelte';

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

<div class="head">
  <h1>Agents</h1>
  <button disabled={loading} onclick={load}>{loading ? 'Checking…' : 'Check again'}</button>
</div>
{#if error}<p class="error">{error}</p>{/if}

<div class="agents">
  {#each agents as t (t.name)}
    <div class="card agent">
      <div class="title">
        <AgentIcon tool={t.name} dim={!t.available} size={22} />
        <strong>{AGENT_LABELS[t.name]}</strong>
      </div>
      {#if t.available}
        <p>
          <span class="badge {t.tested ? 'ok' : 'warn'}"
            >{t.version ?? 'unknown version'}{t.tested ? '' : ' · untested'}</span
          >
          {#if t.credentials_found === true}
            <span class="badge ok">signed in</span>
          {:else if t.credentials_found === false}
            <span class="badge bad">not signed in</span>
          {:else}
            <span class="badge" title="This tool does not show its sign-in state in a file"
              >sign-in unknown</span
            >
          {/if}
        </p>
      {:else}
        <p><span class="badge">not installed</span></p>
      {/if}
      {#if t.problem}<p class="muted small">{t.problem}</p>{/if}
      <div class="card-actions">
        {#if t.available}
          <button
            class={t.credentials_found === false ? 'primary small-button' : 'small-button'}
            onclick={() => (signingIn = t.name)}
          >
            {t.credentials_found === true ? 'Sign in again' : 'Sign in'}
          </button>
        {/if}
        <button class="link small" onclick={() => (details[t.name] = !details[t.name])}>
          {details[t.name] ? 'Hide details' : 'Show details'}
        </button>
      </div>
      {#if details[t.name]}
        <dl class="small">
          {#if t.program}
            <dt>Program</dt>
            <dd class="mono">{t.program}</dd>
          {/if}
          <dt>Global skill folders</dt>
          {#each skills.roots.filter((r) => r.tools.includes(t.name)) as r (r.path)}
            <dd class="mono" class:muted={!r.exists}>
              {r.path}{r.exists ? '' : ' (not created)'}
            </dd>
          {/each}
        </dl>
      {/if}
    </div>
  {/each}
</div>

<div class="card">
  <div class="head">
    <h2>Global skills</h2>
    <div class="tools">
      <input bind:value={filter} placeholder="Filter skills" aria-label="Filter skills" />
      <button class="icon-button" title="Add skill" aria-label="Add skill" onclick={() => (adding = true)}>
        <svg viewBox="0 0 16 16" width="16" height="16" aria-hidden="true">
          <path d="M8 3v10M3 8h10" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" />
        </svg>
      </button>
    </div>
  </div>
  {#if skills.skills.length === 0}
    <p class="muted">{loading ? 'Loading…' : 'No skills registered.'}</p>
  {:else}
    <table>
      <thead>
        <tr><th>Name</th><th>Agents</th><th>Description</th><th>Location</th><th></th></tr>
      </thead>
      <tbody>
        {#each shown as s (s.name)}
          <tr>
            <td><strong>{s.name}</strong></td>
            <td class="icons">
              {#each s.tools as tool (tool)}<AgentIcon {tool} />{/each}
            </td>
            <td class="desc">
              {s.description ?? ''}
              {#each s.problems as p, i (i)}<div class="warn-text small">{p}</div>{/each}
            </td>
            <td class="mono small">
              {#each s.locations as l (l)}<div>{l}</div>{/each}
            </td>
            <td class="actions">
              <button
                class="icon-button"
                title="Edit {s.name}"
                aria-label="Edit {s.name}"
                onclick={() => (editing = s.name)}
              >
                <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true">
                  <path
                    d="M10.5 2.5l3 3L6 13H3v-3l7.5-7.5z"
                    fill="none"
                    stroke="currentColor"
                    stroke-width="1.4"
                    stroke-linejoin="round"
                  />
                </svg>
              </button>
              <button
                class="icon-button delete"
                title="Delete {s.name}"
                aria-label="Delete {s.name}"
                onclick={() => (deleting = s.name)}
              >
                <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true">
                  <path
                    d="M3 4.5h10M6.5 4.5V3h3v1.5M4.5 4.5l.7 8.5h5.6l.7-8.5M6.8 7v4M9.2 7v4"
                    fill="none"
                    stroke="currentColor"
                    stroke-width="1.3"
                    stroke-linecap="round"
                    stroke-linejoin="round"
                  />
                </svg>
              </button>
            </td>
          </tr>
        {:else}
          <tr><td colspan="5" class="muted">No match.</td></tr>
        {/each}
      </tbody>
    </table>
  {/if}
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
  .tools {
    display: flex;
    gap: 8px;
    align-items: center;
  }

  .icon-button {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 32px;
    height: 32px;
    padding: 0;
    color: var(--muted);
  }

  .icon-button:hover {
    color: var(--accent);
    border-color: var(--accent);
  }

  .icon-button.delete:hover {
    color: var(--danger);
    border-color: var(--danger);
  }

  .actions {
    white-space: nowrap;
  }

  .actions .icon-button + .icon-button {
    margin-left: 6px;
  }

  .head {
    display: flex;
    justify-content: space-between;
    align-items: baseline;
    gap: 12px;
  }

  .agents {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(240px, 1fr));
    gap: 16px;
    margin-bottom: 16px;
  }

  .agent {
    margin-bottom: 0;
  }

  .agent p {
    margin: 8px 0 0;
    display: flex;
    gap: 6px;
    flex-wrap: wrap;
  }

  .title {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  button.link {
    border: none;
    background: none;
    padding: 0;
    color: var(--accent);
  }

  .card-actions {
    display: flex;
    align-items: center;
    gap: 12px;
    margin-top: 10px;
  }

  .small-button {
    padding: 4px 10px;
    font-size: 13px;
  }

  dl {
    margin: 8px 0 0;
  }

  dt {
    color: var(--muted);
    margin-top: 6px;
  }

  dd {
    margin: 2px 0 0;
    overflow-wrap: anywhere;
  }

  .small {
    font-size: 12.5px;
  }

  .icons {
    white-space: nowrap;
  }

  .icons :global(.icon) {
    margin-right: 4px;
  }

  .desc {
    max-width: 480px;
  }

  .warn-text {
    color: var(--warn);
  }
</style>
