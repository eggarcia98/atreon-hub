<script lang="ts">
  // Agents at a glance: which are installed and signed in, and the global
  // skills each one can see.
  import { onMount } from 'svelte';
  import { AGENT_LABELS, AGENTS, api, errorMessage, type Skills, type Tool } from '../lib/api';
  import AgentIcon from '../lib/AgentIcon.svelte';

  let tools = $state<Tool[]>([]);
  let skills = $state<Skills>({ roots: [], skills: [] });
  let error = $state('');
  let loading = $state(true);
  let filter = $state('');

  const agents = $derived(
    AGENTS.map((name) => tools.find((t) => t.name === name)).filter((t): t is Tool => !!t),
  );
  const installed = $derived(agents.filter((t) => t.available).map((t) => t.name));

  const shown = $derived.by(() => {
    const q = filter.trim().toLowerCase();
    if (!q) return skills.skills;
    return skills.skills.filter(
      (s) => s.name.toLowerCase().includes(q) || (s.description ?? '').toLowerCase().includes(q),
    );
  });

  /** Installed agents that do not see the skill. */
  const missingFor = (tools: string[]) => installed.filter((t) => !tools.includes(t));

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
        <AgentIcon tool={t.name} dim={!t.available} />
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
        <p class="mono muted path">{t.program}</p>
      {:else}
        <p><span class="badge">not installed</span></p>
      {/if}
      {#if t.problem}<p class="muted small">{t.problem}</p>{/if}
    </div>
  {/each}
</div>

<div class="card">
  <div class="head">
    <h2>Global skills</h2>
    <input bind:value={filter} placeholder="Filter skills" aria-label="Filter skills" />
  </div>
  <p class="muted small">
    Skills in the service user's folders, visible in every task. Where each agent looks:
  </p>
  <ul class="roots">
    {#each skills.roots as r (r.path)}
      <li class:missing={!r.exists}>
        <span class="mono">{r.path}</span>
        {#each r.tools as tool (tool)}<AgentIcon {tool} />{/each}
        {#if !r.exists}<span class="muted small">(no folder)</span>{/if}
      </li>
    {/each}
  </ul>

  {#if skills.skills.length === 0}
    <p class="muted">{loading ? 'Loading…' : 'No global skills found.'}</p>
  {:else}
    <table>
      <thead>
        <tr><th>Name</th><th>Agents</th><th>Description</th><th>Location</th><th>Missing for</th></tr>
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
            <td class="icons">
              {#each missingFor(s.tools) as tool (tool)}<AgentIcon {tool} dim />{:else}<span
                  class="muted">—</span
                >{/each}
            </td>
          </tr>
        {:else}
          <tr><td colspan="5" class="muted">No match.</td></tr>
        {/each}
      </tbody>
    </table>
  {/if}
</div>

<style>
  .head {
    display: flex;
    justify-content: space-between;
    align-items: baseline;
    gap: 12px;
  }

  .agents {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(240px, 1fr));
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

  .path {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    display: block !important;
  }

  .small {
    font-size: 12.5px;
  }

  .roots {
    list-style: none;
    padding: 0;
    margin: 0 0 16px;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .roots li {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .roots li.missing .mono {
    color: var(--muted);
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
