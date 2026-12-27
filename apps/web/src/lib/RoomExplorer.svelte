<script lang="ts">
  // The room's files as a tree, in a panel beside the session. A click on
  // a file opens it in a tab of the room. Uploads, downloads and search
  // stay in the Files view, which "Open in Files" reaches.
  import { onMount } from 'svelte';
  import { api, errorMessage, type Folder, type Room } from './api';
  import ChangesPanel from './ChangesPanel.svelte';
  import CheatSheet from './CheatSheet.svelte';
  import DeviceView from './DeviceView.svelte';
  import { refreshSimulator, simulator } from './devices.svelte';
  import { dragSplitter } from './drag';
  import Icon from './Icon.svelte';
  import { openFiles as openFilesView } from './router.svelte';
  import { activeFile, openFile, roomTabs, savePanel, togglePanel, type PanelView } from './roomTabs.svelte';

  let { room, phone = false, onclose = togglePanel }: { room: Room; phone?: boolean; onclose?: () => void } = $props();
  // Devices are offered only while the simulator is on.
  const view = $derived<PanelView>(
    phone ? 'files' : roomTabs.panel.view === 'devices' && !simulator.enabled ? 'files' : roomTabs.panel.view,
  );
  const views = $derived<[PanelView, string][]>([
    ['files', 'Explorer'],
    ['changes', 'Changes'],
    ...(simulator.enabled ? [['devices', 'Devices'] as [PanelView, string]] : []),
  ]);
  onMount(() => void refreshSimulator());

  /** A phone needs more room than a file tree: widen when there is room. */
  function showView(next: PanelView) {
    if (next === 'devices' && panel?.parentElement) {
      const width = Math.min(440, Math.floor(panel.parentElement.clientWidth / 2));
      if (width > roomTabs.panel.width) roomTabs.panel.width = width;
    }
    roomTabs.panel.view = next;
    savePanel();
  }

  // `<rooms>/<room folder>`: the folder holding the room's worktrees and .atreon.
  const root = $derived(room.members[0]?.path.replace(/\/[^/]+\/?$/, '') ?? '');

  let folders = $state<Record<string, Folder>>({});
  let errors = $state<Record<string, string>>({});
  let expanded = $state<Record<string, boolean>>({});
  let selectedFolder = $state('');
  const destination = $derived(selectedFolder || room.members.find((member) => member.state === 'created')?.path || '');
  let creation = $state<{ dir: string; kind: 'file' | 'dir' } | null>(null);
  let entryName = $state('');
  let createError = $state('');
  let creating = $state(false);
  let nameInput: HTMLInputElement | undefined = $state();

  $effect(() => {
    if (!creating) nameInput?.focus();
  });

  function startCreation(kind: 'file' | 'dir') {
    creation = { dir: destination, kind };
    entryName = '';
    createError = '';
    nameInput?.focus();
  }

  async function createEntry(event: SubmitEvent) {
    event.preventDefault();
    if (!creation || creating || !entryName.trim()) return;
    const { dir, kind } = creation;
    creating = true;
    createError = '';
    try {
      const { path } = await api.createFileEntry(dir, entryName, kind);
      creation = null;
      expanded[dir] = true;
      await load(dir);
      if (kind === 'file') openFile(room.id, path);
    } catch (e) {
      createError = errorMessage(e);
    } finally {
      creating = false;
    }
  }

  async function load(path: string) {
    try {
      folders[path] = await api.listDir(path);
      delete errors[path];
    } catch (e) {
      errors[path] = errorMessage(e);
    }
  }

  function toggle(path: string) {
    selectedFolder = path;
    expanded[path] = !expanded[path];
    if (expanded[path] && !folders[path]) void load(path);
  }

  async function refresh() {
    const open = [root, ...Object.keys(expanded).filter((p) => expanded[p])];
    folders = {};
    await Promise.all(open.map(load));
  }

  $effect(() => {
    if (root && !folders[root]) void load(root);
  });

  const shown = $derived(activeFile(room.id));

  // Resizing from the panel's left edge, saved on release. The panel never
  // takes more than half of the session area.
  let panel: HTMLElement | undefined = $state();
  function startResize(e: PointerEvent) {
    const startX = e.clientX;
    const startW = panel?.getBoundingClientRect().width ?? roomTabs.panel.width;
    dragSplitter(
      e,
      'x',
      (x) => {
        roomTabs.panel.width = Math.round(Math.min(600, Math.max(200, startW + startX - x)));
      },
      savePanel,
    );
  }

  function resizeKey(e: KeyboardEvent) {
    const step = e.shiftKey ? 48 : 16;
    if (e.key === 'ArrowLeft') roomTabs.panel.width = Math.min(600, roomTabs.panel.width + step);
    else if (e.key === 'ArrowRight') roomTabs.panel.width = Math.max(200, roomTabs.panel.width - step);
    else return;
    e.preventDefault();
    savePanel();
  }
</script>

{#snippet tree(path: string, depth: number)}
  {#if errors[path]}
    <p class="error" style:padding-left="{depth * 14 + 8}px">{errors[path]}</p>
  {:else if !folders[path]}
    <p class="muted" style:padding-left="{depth * 14 + 8}px">Loading…</p>
  {:else}
    {#each folders[path].entries as e (e.name)}
      {@const child = `${path}/${e.name}`}
      {#if e.kind === 'dir'}
        <button class="node" class:current={destination === child} aria-expanded={!!expanded[child]} style:padding-left="{depth * 14 + 6}px" onclick={() => toggle(child)} title={child}>
          <Icon name={expanded[child] ? 'chevron-down' : 'chevron-right'} size={12} />
          <Icon name="folder" size={14} />
          <span class="name">{e.label ?? e.name}</span>
        </button>
        {#if expanded[child]}{@render tree(child, depth + 1)}{/if}
      {:else}
        <button
          class="node"
          class:current={shown === child}
          style:padding-left="{depth * 14 + 24}px"
          onclick={() => openFile(room.id, child)}
          title={child}
        >
          <Icon name="file" size={14} />
          <span class="name">{e.name}</span>
        </button>
      {/if}
    {/each}
    {#if folders[path].entries.length === 0}
      <p class="muted" style:padding-left="{depth * 14 + 24}px">Empty</p>
    {/if}
    {#if folders[path].truncated}
      <p class="muted" style:padding-left="{depth * 14 + 24}px">More entries not shown</p>
    {/if}
  {/if}
{/snippet}

<aside
  class="explorer"
  class:phone
  bind:this={panel}
  style:width="{roomTabs.panel.width}px"
  aria-label="Room files"
>
  {#if !phone}
    <!-- A focusable separator is the ARIA pattern for a resizable split. -->
    <!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
    <div
      class="grip"
      role="separator"
      aria-orientation="vertical"
      aria-label="Resize the panel"
      aria-valuenow={roomTabs.panel.width}
      aria-valuemin={200}
      aria-valuemax={600}
      tabindex="0"
      title="Drag to resize"
      onpointerdown={startResize}
      onkeydown={resizeKey}
    ></div>
  {/if}
  <header>
    {#if !phone}
      <span class="views" role="tablist" aria-label="Panel">
        {#each views as [v, label] (v)}
          <button role="tab" class="view" class:on={view === v} aria-selected={view === v} onclick={() => showView(v)}>{label}</button>
        {/each}
      </span>
    {:else}
      <span class="views">Explorer</span>
    {/if}
    {#if view === 'files'}
      <button class="ghost icon" title="Refresh" aria-label="Refresh" onclick={refresh}>
        <Icon name="refresh" size={14} />
      </button>
      <button
        class="ghost icon"
        title="Open in Files (upload, download, search)"
        aria-label="Open in Files"
        onclick={() => openFilesView(root)}
      >
        <Icon name="external" size={14} />
      </button>
    {/if}
    <button class="ghost icon" title="Hide the explorer" aria-label="Hide the explorer" onclick={onclose}>
      <Icon name="x" size={14} />
    </button>
  </header>
  {#if view === 'files'}
    <div class="create-actions">
      <button class="small" disabled={creating || !destination || folders[destination]?.writable === false} onclick={() => startCreation('file')}>
        <Icon name="plus" size={12} />New file
      </button>
      <button class="small" disabled={creating || !destination || folders[destination]?.writable === false} onclick={() => startCreation('dir')}>
        <Icon name="plus" size={12} />New folder
      </button>
    </div>
    {#if creation}
      <form class="create-entry" onsubmit={createEntry}>
        <label>
          {creation.kind === 'file' ? 'File name' : 'Folder name'}
          <input bind:this={nameInput} bind:value={entryName} required disabled={creating} />
        </label>
        <p class="muted">In {creation.dir.slice(root.length + 1)}</p>
        {#if createError}<p class="error" role="alert">{createError}</p>{/if}
        <div class="create-actions">
          <button class="primary small" disabled={creating || !entryName.trim()}>Create</button>
          <button class="small" type="button" disabled={creating} onclick={() => (creation = null)}>Cancel</button>
        </div>
      </form>
    {/if}
  {/if}
  {#if view === 'devices'}
    {#key room.id}<DeviceView room={room.id} />{/key}
  {:else}
    <div class="nodes">
      {#if view === 'changes'}
        <ChangesPanel {room} />
      {:else if root}{@render tree(root, 0)}{/if}
    </div>
    <CheatSheet room={room.id} />
  {/if}
</aside>

<style>
  .explorer {
    position: relative;
    display: flex;
    flex-direction: column;
    flex-shrink: 0;
    min-width: 0;
    max-width: 50%;
    border: 1px solid var(--line);
    border-radius: var(--r-md);
    background: var(--surface);
    overflow: hidden;
  }

  .explorer.phone {
    flex: 1;
    max-width: none;
  }

  .grip {
    position: absolute;
    left: 0;
    top: 0;
    bottom: 0;
    width: 7px;
    cursor: col-resize;
    touch-action: none;
    z-index: 1;
  }

  /* A thin accent line shows where the panel can be dragged. */
  .grip::after {
    content: '';
    position: absolute;
    left: 0;
    top: 0;
    bottom: 0;
    width: 2px;
    background: transparent;
    transition: background-color 0.12s var(--ease-out);
  }

  .grip:hover::after,
  .grip:focus-visible::after,
  :global(body.dragging-x) .grip::after {
    background: var(--accent);
  }

  .grip:focus-visible {
    outline: none;
  }

  header {
    display: flex;
    align-items: center;
    gap: 2px;
    flex-wrap: wrap;
    min-height: 38px;
    padding: 4px 6px 4px 12px;
    border-bottom: 1px solid var(--line);
    flex-shrink: 0;
  }

  .views {
    flex: 1;
    display: flex;
    flex-wrap: wrap;
    gap: 2px;
  }

  .view {
    height: 26px;
    padding: 0 8px;
    border: none;
    background: transparent;
    box-shadow: none;
    font-size: var(--fs-xs);
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.04em;
    color: var(--ink-3);
  }

  .view.on {
    color: var(--ink);
    background: var(--chrome-hover);
  }

  .icon {
    width: 26px;
    height: 26px;
    padding: 0;
  }

  .nodes {
    flex: 1;
    overflow: auto;
    padding: 4px 0;
  }

  .create-actions {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
  }

  .explorer > .create-actions,
  .create-entry {
    padding: 6px 8px;
    border-bottom: 1px solid var(--line);
  }

  .create-entry {
    overflow-wrap: anywhere;
  }

  .node {
    display: flex;
    align-items: center;
    gap: 5px;
    width: 100%;
    height: 24px;
    padding-right: 8px;
    border: none;
    border-radius: 0;
    background: transparent;
    box-shadow: none;
    justify-content: flex-start;
    font-weight: 400;
    color: var(--ink-2);
    user-select: none;
  }

  .node:hover {
    background: var(--chrome-hover);
  }

  .node.current {
    background: var(--accent-soft, var(--chrome-hover));
    color: var(--ink);
  }

  .name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  p {
    margin: 2px 0;
    font-size: var(--fs-sm);
  }
</style>
