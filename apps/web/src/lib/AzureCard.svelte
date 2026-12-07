<script lang="ts">
  // The room's Azure tab: the linked work item and its descendants, as a
  // snapshot. Work item text is shown as plain text, never as HTML.
  import { onMount } from 'svelte';
  import { api, errorMessage, type AzureSnapshot } from './api';
  import Icon from './Icon.svelte';
  import { go } from './router.svelte';

  let { roomId }: { roomId: number } = $props();

  let snapshot = $state<AzureSnapshot | null>(null);
  let configured = $state(true);
  let loaded = $state(false);
  let busy = $state(false);
  let error = $state('');
  let itemId = $state('');
  let tree = $state(true);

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

  const root = $derived(snapshot?.items[0] ?? null);
  const rest = $derived(snapshot?.items.slice(1) ?? []);
  const done = $derived(rest.filter((i) => /^(done|closed|resolved|removed|completed)$/i.test(i.state)).length);

  async function load() {
    try {
      const [integrations, snap] = await Promise.all([api.integrations(), api.roomAzure(roomId)]);
      configured = integrations.azure_devops !== null;
      snapshot = snap;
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
      snapshot = await api.linkAzure(roomId, id, tree);
      itemId = '';
    });
  };

  const refresh = () => act(async () => void (snapshot = await api.refreshAzure(roomId)));

  const unlink = () => {
    if (!confirm('Remove the link from this room? Nothing changes in Azure DevOps.')) return;
    return act(async () => {
      await api.unlinkAzure(roomId);
      snapshot = null;
    });
  };

  const when = (iso: string) => new Date(iso).toLocaleString();

  // Agents link, refresh and unlink with `atreon azure` while this tab is
  // open, so the snapshot (a small local file) is read again every few
  // seconds while the page is visible.
  async function poll() {
    if (busy || document.hidden) return;
    try {
      const snap = await api.roomAzure(roomId);
      if (busy) return;
      const key = (s: AzureSnapshot | null) => (s ? `${s.root}\n${s.fetched_at}` : '');
      if (key(snap) !== key(snapshot)) snapshot = snap;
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
{:else if !configured && !snapshot}
  <div class="empty">
    <p>Azure DevOps is not connected to this instance.</p>
    <button class="small" onclick={() => go('/integrations')}><Icon name="plug" size={14} />Set up in Integrations</button>
  </div>
{:else if !snapshot || !root}
  <form class="link-form" onsubmit={link}>
    <p class="muted">
      Link an epic, story, bug or task to this room. Agents can also do it when you ask them, with
      <code>atreon azure link &lt;id&gt; --tree</code>.
    </p>
    <div class="row">
      <!-- svelte-ignore a11y_autofocus -->
      <input bind:value={itemId} placeholder="Work item ID" inputmode="numeric" autofocus />
      <label class="check"><input type="checkbox" bind:checked={tree} />With its children</label>
      <button class="primary" disabled={busy || !itemId.trim()}>{busy ? 'Reading…' : 'Link'}</button>
    </div>
  </form>
{:else}
  <section class="root">
    <div class="head">
      <span class="kind" style:--c={color(root.kind)}>{root.kind}</span>
      <a class="id" href={root.url} target="_blank" rel="noreferrer noopener">#{root.id}<Icon name="external" size={12} /></a>
      <span class="state">{root.state}</span>
      <span class="spacer"></span>
      <button class="icon" disabled={busy} title="Read again from Azure DevOps" aria-label="Refresh" onclick={refresh}><Icon name="refresh" /></button>
      <button class="icon danger" disabled={busy} title="Remove the link" aria-label="Unlink" onclick={unlink}><Icon name="x" /></button>
    </div>
    <h3>{root.title}</h3>
    {#if root.assigned_to}<p class="muted small">Assigned to {root.assigned_to}</p>{/if}
    {#if root.summary}<div class="summary">{root.summary}</div>{/if}
  </section>

  {#if rest.length > 0}
    <div class="list-head">
      <span>Linked work items</span>
      <span class="muted">{done} of {rest.length} done</span>
    </div>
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
    {#if snapshot.truncated}<p class="muted small">Only the first {snapshot.items.length} work items are shown.</p>{/if}
  {:else if snapshot.tree}
    <p class="muted small">No child work items.</p>
  {/if}

  <p class="muted small foot">
    {snapshot.organization}/{snapshot.project} · read {when(snapshot.fetched_at)}
  </p>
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

  .list-head {
    display: flex;
    justify-content: space-between;
    margin: 18px 0 6px;
    font-weight: 600;
    font-size: var(--fs-sm);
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
