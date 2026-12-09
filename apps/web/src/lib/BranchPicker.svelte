<script lang="ts">
  // Picks an existing branch for a new room: fetches the chosen repositories,
  // lists their local and origin branches, and filters them as the operator
  // types. Typing a name that is not listed is still allowed.
  import { untrack } from 'svelte';
  import { api, errorMessage, type Branch } from './api';

  let { value = $bindable(''), repoIds }: { value: string; repoIds: string[] } = $props();

  type Option = {
    name: string;
    local: boolean;
    remote: boolean;
    inUse: string[];
    missing: string[];
  };

  const listId = `branch-list-${Math.random().toString(36).slice(2)}`;
  let byRepo = $state<Record<string, Branch[]>>({});
  let loading = $state(0);
  let failed = $state<string[]>([]);
  let open = $state(false);
  let active = $state(-1);

  // Fetch each repository once per modal, then read its branches.
  const requested = new Set<string>();
  $effect(() => {
    const ids = [...repoIds];
    untrack(() => load(ids));
  });

  function load(ids: string[]) {
    for (const id of ids) {
      if (requested.has(id)) continue;
      requested.add(id);
      loading++;
      void (async () => {
        try {
          await api.fetchRepository(id).catch(() => {
            // Offline remote: local and already fetched branches still list.
            failed = [...failed, id];
          });
          byRepo[id] = await api.branches(id);
        } catch (e) {
          failed = [...failed, `${id} (${errorMessage(e)})`];
        } finally {
          loading--;
        }
      })();
    }
  }

  const options = $derived.by(() => {
    const map = new Map<string, Option>();
    for (const id of repoIds) {
      for (const b of byRepo[id] ?? []) {
        const o = map.get(b.name) ?? { name: b.name, local: false, remote: false, inUse: [], missing: [] };
        o.local ||= b.local;
        o.remote ||= b.remote;
        if (b.in_use) o.inUse.push(id);
        map.set(b.name, o);
      }
    }
    for (const o of map.values()) {
      o.missing = repoIds.filter((id) => byRepo[id] && !byRepo[id].some((b) => b.name === o.name));
    }
    return [...map.values()];
  });

  const matches = $derived.by(() => {
    const q = value.trim().toLowerCase();
    const hits = q ? options.filter((o) => o.name.toLowerCase().includes(q)) : options;
    // Names that start with the query first, then the rest; usable ones before those in use.
    return hits
      .map((o) => ({ o, rank: (o.inUse.length ? 2 : 0) + (q && !o.name.toLowerCase().startsWith(q) ? 1 : 0) }))
      .sort((a, b) => a.rank - b.rank || a.o.name.localeCompare(b.o.name))
      .slice(0, 60)
      .map((x) => x.o);
  });

  const chosen = $derived(options.find((o) => o.name === value.trim()));

  function pick(o: Option) {
    if (o.inUse.length) return;
    value = o.name;
    open = false;
    active = -1;
  }

  function onkeydown(event: KeyboardEvent) {
    if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      event.preventDefault();
      open = true;
      if (matches.length === 0) return;
      const step = event.key === 'ArrowDown' ? 1 : -1;
      active = (active + step + matches.length) % matches.length;
      document.getElementById(`${listId}-${active}`)?.scrollIntoView({ block: 'nearest' });
    } else if (event.key === 'Enter' && open && active >= 0 && matches[active]) {
      event.preventDefault();
      pick(matches[active]);
    } else if (event.key === 'Escape' && open) {
      // Close the list, not the modal.
      event.stopPropagation();
      open = false;
    }
  }
</script>

<div class="picker">
  <input
    class="mono"
    bind:value
    placeholder={loading ? 'Fetching branches…' : 'Type or pick a branch'}
    maxlength="255"
    required
    autocomplete="off"
    spellcheck="false"
    aria-label="Existing branch"
    role="combobox"
    aria-expanded={open}
    aria-controls={listId}
    aria-autocomplete="list"
    aria-activedescendant={active >= 0 ? `${listId}-${active}` : undefined}
    onfocus={() => (open = true)}
    onclick={() => (open = true)}
    oninput={() => {
      open = true;
      active = -1;
    }}
    onblur={() => (open = false)}
    {onkeydown}
  />
  {#if open}
    <ul class="list" id={listId} role="listbox">
      {#if loading && options.length === 0}
        <li class="empty">Fetching branches…</li>
      {:else if matches.length === 0}
        <li class="empty">
          {options.length === 0 ? 'No branches found.' : 'No branch matches; the name is used as typed.'}
        </li>
      {:else}
        {#each matches as o, i (o.name)}
          <li
            id="{listId}-{i}"
            role="option"
            aria-selected={i === active}
            aria-disabled={o.inUse.length > 0}
            class:active={i === active}
            class:disabled={o.inUse.length > 0}
            onmousedown={(e) => {
              e.preventDefault();
              pick(o);
            }}
            onmouseenter={() => (active = i)}
          >
            <span class="name">{o.name}</span>
            <span class="tags">
              {#if o.inUse.length}<span class="tag warn">checked out</span>{/if}
              {#if o.missing.length}<span class="tag" title="Not in {o.missing.join(', ')}">not in {o.missing.length === 1 ? o.missing[0] : `${o.missing.length} repos`}</span>{/if}
              {#if o.local}<span class="tag">local</span>{/if}
              {#if o.remote}<span class="tag">origin</span>{/if}
            </span>
          </li>
        {/each}
      {/if}
    </ul>
  {/if}
</div>

{#if chosen?.inUse.length}
  <span class="note warn">Checked out in {chosen.inUse.join(', ')}; a room cannot take it until that worktree is released.</span>
{:else if chosen?.missing.length}
  <span class="note warn">Not in {chosen.missing.join(', ')}; creating the room will fail there.</span>
{:else if failed.length}
  <span class="note">Could not fetch {failed.join(', ')}; showing the branches the clone already has.</span>
{/if}

<style>
  .picker {
    position: relative;
  }

  .picker input {
    width: 100%;
  }

  .list {
    position: absolute;
    z-index: 10;
    top: calc(100% + 4px);
    left: 0;
    right: 0;
    max-height: 240px;
    overflow-y: auto;
    margin: 0;
    padding: 4px;
    list-style: none;
    border: 1px solid var(--line);
    border-radius: var(--r-md);
    background: var(--surface);
    box-shadow: var(--shadow-pop);
  }

  .list li {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    min-height: 28px;
    padding: 0 8px;
    border-radius: var(--r-sm);
    color: var(--ink);
    font-weight: 400;
    cursor: pointer;
  }

  .list li.active {
    background: var(--chrome-hover);
  }

  .list li.disabled {
    color: var(--ink-3);
    cursor: default;
  }

  .list li.empty {
    color: var(--ink-3);
    font-size: var(--fs-sm);
    cursor: default;
  }

  .name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-family: var(--font-mono);
    font-size: var(--fs-sm);
  }

  .tags {
    display: flex;
    flex-shrink: 0;
    gap: 4px;
  }

  .tag {
    padding: 0 6px;
    border-radius: var(--r-sm);
    background: var(--chrome);
    color: var(--ink-2);
    font-size: var(--fs-xs);
    line-height: 18px;
  }

  .tag.warn {
    background: var(--warn-soft);
    color: var(--warn);
  }

  .note {
    color: var(--ink-3);
    font-size: var(--fs-sm);
    font-weight: 400;
  }

  .note.warn {
    color: var(--warn);
  }
</style>
