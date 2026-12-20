<script lang="ts">
  // The overview, shown when no session is in view: what is running, the
  // rooms touched last, and whether agents and repositories are ready.
  import { onMount } from 'svelte';
  import { AGENT_LABELS, AGENTS, api, type Instance, type Repository, type Tool } from '../lib/api';
  import AgentIcon from '../lib/AgentIcon.svelte';
  import { ago, data, ensureRun, isOpen } from '../lib/data.svelte';
  import Icon from '../lib/Icon.svelte';
  import { go, openSession, openRoom, ui } from '../lib/router.svelte';
  import RoomIndicator from '../lib/RoomIndicator.svelte';
  import StateBadge from '../lib/StateBadge.svelte';

  let { instance }: { instance: Instance } = $props();

  let tools = $state<Tool[]>([]);
  let repos = $state<Repository[]>([]);
  let loaded = $state(false);

  const running = $derived(data.rooms.filter((t) => t.active_run || t.active_console));
  const open = $derived(data.rooms.filter(isOpen));
  const recent = $derived(
    [...open].sort((a, b) => b.updated_at.localeCompare(a.updated_at)).slice(0, 6),
  );
  const agents = $derived(
    AGENTS.map((n) => tools.find((t) => t.name === n)).filter((t): t is Tool => !!t),
  );
  const agentsRunning = $derived(data.rooms.filter((t) => t.active_run).length);

  const plural = (n: number, one: string, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;

  onMount(async () => {
    try {
      [tools, repos] = await Promise.all([api.tools(), api.repositories()]);
    } catch {
      // Keep the overview usable while the connection recovers.
    } finally {
      loaded = true;
    }
  });
</script>

<div class="page">
  <header>
    <h1>Overview</h1>
    <p class="summary">
      {#if data.loaded}
        {plural(open.length, 'open room')}, {agentsRunning === 0
          ? 'no agent running'
          : `${plural(agentsRunning, 'agent')} running`} on <strong>{instance.name}</strong>.
      {:else}
        Loading…
      {/if}
    </p>
  </header>

  <div class="grid">
    <div class="col">
      <section class="panel">
        <div class="panel-head">
          <h2>Running now</h2>
        </div>
        {#if running.length}
          <ul class="rows">
            {#each running as t (t.id)}
              {@const run = ensureRun(t.active_run)}
              <li>
                <button class="row-button" onclick={() => openSession((t.active_run ?? t.active_console)!)}>
                  {#if t.active_run && run?.tool}
                    <AgentIcon tool={run.tool} size={18} />
                  {:else}
                    <span class="glyph"><Icon name="terminal" /></span>
                  {/if}
                  <span class="main">
                    <span class="title">{t.title}</span>
                    <span class="meta">
                      {t.active_run ? AGENT_LABELS[run?.tool ?? ''] ?? 'Agent' : 'Console'}
                      {#if t.active_run && t.active_console}· console open{/if}
                      {#if run?.started_at}· started {ago(run.started_at)}{/if}
                    </span>
                  </span>
                  <span class="id">#{t.id}</span>
                  <Icon name="chevron-right" size={14} />
                </button>
              </li>
            {/each}
          </ul>
        {:else}
          <div class="empty">
            <p>Nothing is running. Open a room from the sidebar to start an agent in its worktrees.</p>
            <button onclick={() => (ui.newRoom = true)}><Icon name="plus" size={14} />New room</button>
          </div>
        {/if}
      </section>

      <section class="panel">
        <div class="panel-head">
          <h2>Recently active rooms</h2>
        </div>
        {#if recent.length}
          <ul class="rows">
            {#each recent as t (t.id)}
              <li>
                <button class="row-button" onclick={() => openRoom(t.id)}>
                  <RoomIndicator room={t} />
                  <span class="main">
                    <span class="title">{t.title}</span>
                    <span class="meta mono">{t.members.map((m) => m.repo_id).join(' · ')}</span>
                  </span>
                  <span class="when">{ago(t.updated_at)}</span>
                </button>
              </li>
            {/each}
          </ul>
        {:else if data.loaded}
          <div class="empty">
            <p>No open rooms. A room gives each repository its own worktree and branch.</p>
          </div>
        {/if}
      </section>
    </div>

    <div class="col">
      <section class="panel">
        <div class="panel-head">
          <h2>Agents</h2>
          <button class="link" onclick={() => go('/agents')}>Manage</button>
        </div>
        <ul class="rows compact">
          {#each agents as t (t.name)}
            <li class="static">
              <AgentIcon tool={t.name} size={18} dim={!t.available} />
              <span class="main">
                <span class="title">{AGENT_LABELS[t.name]}</span>
                <span class="meta">{t.available ? (t.version ?? '') : 'Not installed'}</span>
              </span>
              {#if t.available && t.credentials_found === true}
                <span class="status ok"><Icon name="check-circle" size={15} label="Signed in" /></span>
              {:else if t.available && t.credentials_found === false}
                <button class="link small" onclick={() => go('/agents')}>Sign in</button>
              {/if}
            </li>
          {:else}
            {#if loaded}<li class="static muted">No agent information.</li>{/if}
          {/each}
        </ul>
      </section>

      <section class="panel">
        <div class="panel-head">
          <h2>Repositories</h2>
          <button class="link" onclick={() => go('/repositories')}>Manage</button>
        </div>
        {#if repos.length}
          <ul class="rows compact">
            {#each repos.slice(0, 6) as r (r.id)}
              <li class="static">
                <StateBadge state={r.state} dot />
                <span class="main"><span class="title">{r.id}</span></span>
                <span class="meta mono">{r.default_base ?? ''}</span>
              </li>
            {/each}
          </ul>
          {#if repos.length > 6}
            <p class="more">and {repos.length - 6} more</p>
          {/if}
        {:else if loaded}
          <div class="empty">
            <p>Clone a repository to create rooms on it.</p>
            <button onclick={() => go('/repositories')}>Add repository</button>
          </div>
        {/if}
      </section>
    </div>
  </div>
</div>

<style>
  .page {
    max-width: 1040px;
    margin: 0 auto;
    padding: 24px 32px 36px;
  }

  header {
    margin-bottom: 18px;
  }

  .summary {
    margin-top: 2px;
    color: var(--ink-3);
    font-size: var(--fs-base);
  }

  .summary strong {
    color: var(--ink);
    font-weight: 600;
  }

  .grid {
    display: grid;
    grid-template-columns: minmax(0, 1.65fr) minmax(0, 1fr);
    gap: 16px;
    align-items: start;
  }

  @media (max-width: 1000px) {
    .grid {
      grid-template-columns: minmax(0, 1fr);
    }
  }

  .col {
    display: flex;
    flex-direction: column;
    gap: 16px;
  }

  .panel {
    background: var(--surface);
    border: 1px solid var(--line);
    border-radius: var(--r-lg);
    padding: 6px;
  }

  .panel-head {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    padding: 10px 12px 8px;
  }

  .rows {
    list-style: none;
    margin: 0;
    padding: 0;
  }

  .rows li + li {
    border-top: 1px solid var(--line);
  }

  .row-button,
  .static {
    width: 100%;
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 7px 12px;
    text-align: left;
  }

  .row-button {
    height: auto;
    justify-content: flex-start;
    border: none;
    border-radius: var(--r-md);
    background: transparent;
    box-shadow: none;
    font-weight: 400;
    color: var(--ink-3);
  }

  .row-button:hover {
    background: var(--sunken);
  }

  .compact .static {
    padding: 6px 12px;
  }

  .glyph {
    color: var(--ink-3);
  }

  .main {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 1px;
  }

  .title {
    color: var(--ink);
    font-weight: 500;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .meta {
    color: var(--ink-3);
    font-size: var(--fs-sm);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .meta.mono {
    font-size: var(--fs-xs);
  }

  .id,
  .when {
    color: var(--ink-3);
    font-size: var(--fs-sm);
    white-space: nowrap;
  }

  .status.ok {
    color: var(--ok);
  }

  .empty {
    padding: 4px 12px 14px;
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 12px;
    color: var(--ink-2);
    max-width: 56ch;
  }

  .more {
    padding: 4px 12px 10px;
    color: var(--ink-3);
    font-size: var(--fs-sm);
  }
</style>
