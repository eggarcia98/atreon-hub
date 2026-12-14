<script lang="ts">
  // The room's Azure tab: the linked work items, each with its descendants,
  // as snapshots. Work item text is shown as plain text, never as HTML.
  import { ask } from './confirm.svelte';
  import { onMount } from 'svelte';
  import { api, errorMessage, type AzureLinks, type AzureSnapshot } from './api';
  import Icon from './Icon.svelte';
  import { go } from './router.svelte';

  let { roomId }: { roomId: number } = $props();

  let links = $state<AzureSnapshot[]>([]);
  let configured = $state(true);
  let loaded = $state(false);
  let busy = $state(false);
  let error = $state('');
  let itemId = $state('');
  let tree = $state(true);
  /** Roots whose descendants are folded away. */
  let folded = $state<Record<number, boolean>>({});

  // Azure's own colours per work item type; others are grey.
  const COLORS: Record<string, string> = {
    Epic: '#e06c00',
    Feature: '#773b93',
    'User Story': '#009ccc',
    'Product Backlog Item': '#009ccc',
    Requirement: '#009ccc',
    Bug: '#cc293d',
    Task: '#d9a800',
    Issue: '#b4009e',
    Impediment: '#b4009e',
  };
  const color = (kind: string) => COLORS[kind] ?? 'var(--ink-3)';
  const isDone = (state: string) => /^(done|closed|resolved|removed|completed)$/i.test(state);

  function show(r: AzureLinks) {
    links = r.links;
  }

  async function load() {
    try {
      const [integrations, r] = await Promise.all([api.integrations(), api.roomAzure(roomId)]);
      configured = integrations.azure_devops !== null;
      show(r);
    } catch (e) {
      error = errorMessage(e);
    } finally {
      loaded = true;
    }
  }

  async function act(f: () => Promise<void>) {
    busy = true;
    error = '';
    try {
      await f();
    } catch (e) {
      error = errorMessage(e);
    } finally {
      busy = false;
    }
  }

  const link = (event: SubmitEvent) => {
    event.preventDefault();
    const id = Number(itemId.replace(/^#/, '').trim());
    if (!Number.isInteger(id) || id <= 0) {
      error = 'Enter a work item ID, for example 1234.';
      return;
    }
    return act(async () => {
      show(await api.linkAzure(roomId, id, tree));
      itemId = '';
    });
  };

  const refresh = () => act(async () => show(await api.refreshAzure(roomId)));

  const unlink = async (s: AzureSnapshot) => {
    const ok = await ask(`Remove #${s.root} from this room? Nothing changes in Azure DevOps.`, {
      confirmLabel: 'Remove',
      danger: true,
    });
    if (!ok) return;
    return act(async () => show(await api.unlinkAzure(roomId, s.root)));
  };

  const when = (iso: string) => new Date(iso).toLocaleString();

  // Agents link, refresh and unlink with `atreon azure` while this tab is
  // open, so the links (a small local file) are read again every few
  // seconds while the page is visible.
  const key = (l: AzureSnapshot[]) => l.map((s) => `${s.root}@${s.fetched_at}`).join(',');
  async function poll() {
    if (busy || document.hidden) return;
    try {
      const r = await api.roomAzure(roomId);
      if (!busy && key(r.links) !== key(links)) show(r);
    } catch {
      // The next poll tries again; actions still report their errors.
    }
  }

  onMount(() => {
    void load();
    const timer = setInterval(poll, 4000);
    return () => clearInterval(timer);
  });
</script>

{#if error}<p class="error">{error}</p>{/if}

{#if !loaded}
  <p class="muted">Loading…</p>
{:else if !configured && links.length === 0}
  <div class="empty">
    <p>Azure DevOps is not connected to this instance.</p>
    <button class="small" onclick={() => go('/integrations')}><Icon name="plug" size={14} />Set up in Integrations</button>
  </div>
{:else}
  {#if links.length > 0}
    <div class="bar">
      <span class="muted small">{links.length} linked work item{links.length === 1 ? '' : 's'}</span>
      <span class="spacer"></span>
      <button class="small" disabled={busy} title="Read every linked work item again from Azure DevOps" onclick={refresh}>
        <Icon name="refresh" size={14} />{busy ? 'Reading…' : 'Refresh all'}
      </button>
    </div>
  {/if}

  {#each links as s (s.root)}
    {@const root = s.items[0]}
    {@const rest = s.items.slice(1)}
    {@const done = rest.filter((i) => isDone(i.state)).length}
    <section class="root">
      <div class="head">
        <span class="kind" style:--c={color(root.kind)}>{root.kind}</span>
        <a class="id" href={root.url} target="_blank" rel="noreferrer noopener">#{root.id}<Icon name="external" size={12} /></a>
        <span class="state">{root.state}</span>
        <span class="spacer"></span>
        <button class="icon danger" disabled={busy} title="Remove this link" aria-label="Unlink #{root.id}" onclick={() => unlink(s)}><Icon name="x" /></button>
      </div>
      <h3>{root.title}</h3>
      {#if root.assigned_to}<p class="muted small">Assigned to {root.assigned_to}</p>{/if}
      {#if root.summary}<div class="summary">{root.summary}</div>{/if}

      {#if rest.length > 0}
        <button class="list-head" onclick={() => (folded[s.root] = !folded[s.root])} aria-expanded={!folded[s.root]}>
          <span><Icon name={folded[s.root] ? 'chevron-right' : 'chevron-down'} size={12} />Children</span>
          <span class="muted">{done} of {rest.length} done</span>
        </button>
        {#if !folded[s.root]}
          <ul class="items">
            {#each rest as item (item.id)}
              <li style:padding-left="{(item.depth - 1) * 18 + 8}px">
                <span class="dot" style:--c={color(item.kind)} title={item.kind}></span>
                <a class="id" href={item.url} target="_blank" rel="noreferrer noopener">#{item.id}</a>
                <span class="title" title={item.title}>{item.title}</span>
                {#if item.assigned_to}<span class="who" title={item.assigned_to}>{item.assigned_to}</span>{/if}
                <span class="state">{item.state}</span>
              </li>
            {/each}
          </ul>
          {#if s.truncated}<p class="muted small">Only the first {s.items.length} work items are shown.</p>{/if}
        {/if}
      {:else if s.tree}
        <p class="muted small">No child work items.</p>
      {/if}

      <p class="muted small foot">{s.organization}/{s.project} · read {when(s.fetched_at)}</p>
    </section>
  {/each}

  {#if configured}
    <form class="link-form" onsubmit={link}>
      <p class="muted">
        {#if links.length === 0}
          Link epics, stories, bugs or tasks to this room; they need not be related. Agents offer to link the work
          items they read, with <code>atreon azure link &lt;id&gt; --tree</code>.
        {:else}
          Link another work item.
        {/if}
      </p>
      <div class="row">
        <input bind:value={itemId} placeholder="Work item ID" inputmode="numeric" />
        <label class="check"><input type="checkbox" bind:checked={tree} />With its children</label>
        <button class="primary" disabled={busy || !itemId.trim()}>{busy ? 'Reading…' : 'Link'}</button>
      </div>
    </form>
  {/if}
{/if}

<style>
  .muted {
    color: var(--ink-3);
  }

  .small {
    font-size: var(--fs-sm);
  }

  .empty {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 10px;
    color: var(--ink-2);
  }

  .link-form .row {
    display: flex;
    gap: 10px;
    align-items: center;
    margin-top: 10px;
  }

  .link-form input:not([type]) {
    width: 160px;
  }

  :global(html.phone) {
    .link-form .row {
      flex-wrap: wrap;
    }

    .link-form input:not([type]) {
      flex: 1;
      min-width: 0;
    }
  }

  .check {
    display: flex;
    align-items: center;
    gap: 6px;
    flex-direction: row;
  }

  .root .head {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .spacer {
    flex: 1;
  }

  .kind {
    font-size: var(--fs-sm);
    font-weight: 600;
    color: var(--c);
    border-left: 3px solid var(--c);
    padding-left: 6px;
  }

  .id {
    display: inline-flex;
    align-items: center;
    gap: 3px;
    font-variant-numeric: tabular-nums;
    color: var(--ink-2);
    text-decoration: none;
  }

  .id:hover {
    color: var(--accent);
  }

  .state {
    font-size: var(--fs-sm);
    color: var(--ink-2);
    white-space: nowrap;
  }

  h3 {
    margin: 8px 0 4px;
    font-size: 15px;
  }

  .summary {
    white-space: pre-wrap;
    margin-top: 10px;
    padding: 10px 12px;
    border-radius: 6px;
    background: var(--sunken);
    border: 1px solid var(--line);
    font-size: var(--fs-sm);
    max-height: 260px;
    overflow: auto;
  }

  .bar {
    display: flex;
    align-items: center;
    margin-bottom: 10px;
  }

  .root {
    padding: 12px 0 4px;
    border-top: 1px solid var(--line);
  }

  .root:first-of-type {
    border-top: 0;
    padding-top: 0;
  }

  .link-form {
    margin-top: 14px;
    padding-top: 12px;
    border-top: 1px solid var(--line);
  }

  .list-head {
    display: flex;
    justify-content: space-between;
    width: 100%;
    margin: 14px 0 6px;
    padding: 0;
    border: 0;
    background: none;
    color: inherit;
    font: inherit;
    font-weight: 600;
    font-size: var(--fs-sm);
    text-align: left;
  }

  .list-head span:first-child {
    display: inline-flex;
    align-items: center;
    gap: 4px;
  }

  .items {
    list-style: none;
    margin: 0;
    padding: 0;
    border-top: 1px solid var(--line);
  }

  .items li {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 6px 8px;
    border-bottom: 1px solid var(--line);
    min-width: 0;
  }

  .dot {
    width: 8px;
    height: 8px;
    border-radius: 2px;
    background: var(--c);
    flex: none;
  }

  .title {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .who {
    color: var(--ink-3);
    font-size: var(--fs-sm);
    max-width: 140px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .foot {
    margin-top: 12px;
  }
</style>
