<script lang="ts">
  // The tabs of the room in view: its sessions (the agent, a console opened
  // on its own) and the files opened from its explorer. Other rooms' tabs
  // stay open and come back when their room is shown. Closing a session tab
  // only hides it here; the agent keeps running on the server.
  import AgentIcon from './AgentIcon.svelte';
  import { data, refreshRun, roomById } from './data.svelte';
  import Icon from './Icon.svelte';
  import { closeTab, openSession, ui } from './router.svelte';
  import {
    activeFile,
    closeFile,
    isDirty,
    parseDiff,
    roomFiles,
    showFile,
    showSession,
  } from './roomTabs.svelte';

  const room = $derived.by(() => {
    if (ui.view.kind !== 'session') return undefined;
    const run = ui.view.run;
    return (
      data.runs[run]?.room_id ??
      data.rooms.find((t) => t.active_run === run || t.active_console === run)?.id
    );
  });
  const sessions = $derived(
    room === undefined ? [] : ui.tabs.filter((id) => data.runs[id]?.room_id === room),
  );
  const files = $derived(roomFiles(room));
  const shownFile = $derived(activeFile(room));

  $effect(() => {
    for (const id of ui.tabs) if (!data.runs[id]) void refreshRun(id);
  });

  function label(id: string): string {
    const run = data.runs[id];
    const room = roomById(run?.room_id);
    const name = room?.title ?? (run ? `Room ${run.room_id}` : 'Session');
    return run?.console ? `${name} · console` : name;
  }

  const fileName = (path: string) => {
    const d = parseDiff(path);
    return (d?.path ?? path).split('/').pop() ?? path;
  };

  function openRun(id: string) {
    if (room !== undefined) showSession(room);
    openSession(id);
  }

  /** Closes a session tab, showing another session of the room if any. */
  function closeRun(id: string) {
    const i = sessions.indexOf(id);
    const rest = sessions.filter((s) => s !== id);
    closeTab(id, rest[Math.min(i, rest.length - 1)]);
  }

  function onFileKey(event: KeyboardEvent, path: string) {
    if (room === undefined) return;
    if (event.key === 'Delete' || (event.key === 'w' && (event.ctrlKey || event.metaKey))) {
      event.preventDefault();
      void closeFile(room, path);
    }
  }

  const live = (id: string) => {
    const s = data.runs[id]?.state;
    return s === 'running' || s === 'starting';
  };

  function onkey(event: KeyboardEvent, id: string) {
    if (event.key === 'Delete' || (event.key === 'w' && (event.ctrlKey || event.metaKey))) {
      event.preventDefault();
      closeRun(id);
    }
  }
</script>

{#if sessions.length || files.length}
  <div class="tabs" role="tablist" aria-label="Room tabs">
    {#each sessions as id (id)}
      {@const run = data.runs[id]}
      {@const active = ui.view.kind === 'session' && ui.view.run === id && !shownFile}
      <div class="tab" class:active class:ended={run && !live(id)}>
        <button
          class="open"
          role="tab"
          aria-selected={active}
          title={label(id)}
          onclick={() => openRun(id)}
          onkeydown={(e) => onkey(e, id)}
        >
          {#if run?.tool && !run.console}
            <AgentIcon tool={run.tool} size={14} dim={!live(id)} />
          {:else}
            <Icon name="terminal" size={14} />
          {/if}
          <span class="name">{label(id)}</span>
          {#if live(id)}
            {@const review = data.activity[id] === 'waiting'}
            <span class="dot" class:review aria-label={review ? 'Needs review' : 'Running'} title={review ? 'Needs review' : undefined}></span>
          {/if}
        </button>
        <button class="close" title="Close tab (the session keeps running)" aria-label="Close tab" onclick={() => closeRun(id)}>
          <Icon name="x" size={13} />
        </button>
      </div>
    {/each}
    {#each files as path (path)}
      {@const active = shownFile === path}
      <div class="tab file" class:active>
        <button
          class="open"
          role="tab"
          aria-selected={active}
          title={parseDiff(path) ? `Review ${parseDiff(path)?.path} (${parseDiff(path)?.scope})` : path}
          onclick={() => room !== undefined && showFile(room, path)}
          onkeydown={(e) => onFileKey(e, path)}
        >
          <Icon name={path.startsWith('diff:') ? 'branch' : 'file'} size={14} />
          <span class="name">{fileName(path)}</span>
          {#if isDirty(path)}<span class="dot" aria-label="Unsaved changes" title="Unsaved changes"></span>{/if}
        </button>
        <button
          class="close"
          title="Close the file"
          aria-label="Close the file"
          onclick={() => room !== undefined && closeFile(room, path)}
        >
          <Icon name="x" size={13} />
        </button>
      </div>
    {/each}
  </div>
{/if}

<style>
  .tabs {
    display: flex;
    align-items: flex-end;
    gap: 2px;
    height: 40px;
    padding: 0 10px;
    background: var(--chrome);
    border-bottom: 1px solid var(--line);
    overflow-x: auto;
    flex-shrink: 0;
    scrollbar-width: none;
  }

  .tab.file {
    min-width: 90px;
    max-width: 200px;
  }

  .tab {
    display: flex;
    align-items: center;
    height: 32px;
    max-width: 240px;
    min-width: 120px;
    border: 1px solid transparent;
    border-bottom: none;
    border-radius: var(--r-md) var(--r-md) 0 0;
    color: var(--ink-2);
    position: relative;
    top: 1px;
  }

  .tab:hover {
    background: var(--chrome-hover);
  }

  .tab.active {
    background: var(--canvas);
    border-color: var(--line);
    color: var(--ink);
  }

  .tab.ended .name {
    color: var(--ink-3);
  }

  .open {
    flex: 1;
    min-width: 0;
    justify-content: flex-start;
    gap: 8px;
    height: 30px;
    padding: 0 4px 0 10px;
    border: none;
    background: transparent;
    box-shadow: none;
    font-weight: 450;
    color: inherit;
  }

  .open:hover {
    background: transparent;
  }

  .name {
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--accent);
    flex-shrink: 0;
  }

  .dot.review {
    width: 7px;
    height: 7px;
    background: var(--warn-dot);
  }

  .close {
    width: 22px;
    height: 22px;
    padding: 0;
    margin-right: 5px;
    border: none;
    background: transparent;
    box-shadow: none;
    color: var(--ink-3);
    opacity: 0;
  }

  .tab:hover .close,
  .tab.active .close,
  .close:focus-visible {
    opacity: 1;
  }

  .close:hover {
    background: var(--chrome-hover);
    color: var(--ink);
  }
</style>
