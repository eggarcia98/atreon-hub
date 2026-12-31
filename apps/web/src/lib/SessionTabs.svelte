<script lang="ts">
  // The tabs of the room in view, on the session's bar: one agent session,
  // one console opened on its own and the files opened from its explorer
  // (one review tab). Opening another session of the room replaces the tab
  // of the same kind. Other rooms' tabs stay open and come back when their
  // room is shown. Closing a session tab only hides it here; the agent keeps
  // running on the server. The room's title is in the sidebar, so tabs name
  // the agent instead.
  import { AGENT_LABELS } from './api';
  import AgentIcon from './AgentIcon.svelte';
  import { data, refreshRun, roomById } from './data.svelte';
  import { browser } from './devices.svelte';
  import Icon from './Icon.svelte';
  import { closeTab, dropTabs, openSession, ui } from './router.svelte';
  import {
    activeFile,
    BROWSER,
    closeFile,
    isDirty,
    parseDiff,
    roomFiles,
    showBrowser,
    showFile,
    showSession,
  } from './roomTabs.svelte';

  let { onrun }: { onrun?: () => void } = $props();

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
  const browsing = $derived(browser.enabled && room !== undefined);

  $effect(() => {
    for (const id of ui.tabs) if (!data.runs[id]) void refreshRun(id);
  });

  // One agent tab and one console tab per room: the one shown stays.
  $effect(() => {
    if (ui.view.kind !== 'session') return;
    const shown = data.runs[ui.view.run];
    if (!shown) return;
    const others = ui.tabs.filter((id) => {
      const r = data.runs[id];
      return id !== shown.id && r?.room_id === shown.room_id && !!r.console === !!shown.console;
    });
    if (others.length) dropTabs(others);
  });

  function label(id: string): string {
    const run = data.runs[id];
    if (!run) return 'Session';
    if (run.console) return 'Console';
    return AGENT_LABELS[run.tool ?? ''] ?? run.tool ?? 'Agent';
  }

  function tooltip(id: string): string {
    const run = data.runs[id];
    const room = roomById(run?.room_id);
    const where = room ? `${room.title} (#${room.id})` : run ? `Room ${run.room_id}` : '';
    const again = run?.session_run && run.session_run > 1 ? ` · continues run ${run.session_run - 1}` : '';
    return `${label(id)} · ${where}${again}`;
  }

  const fileName = (path: string) => {
    const d = parseDiff(path);
    return (d?.path ?? path).split('/').pop() ?? path;
  };

  function openRun(id: string) {
    if (room !== undefined) showSession(room);
    onrun?.();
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

  // Close the shown tab: Cmd+W on macOS, Ctrl+Shift+W elsewhere (as in
  // terminals, so Ctrl+W still reaches the shell), and Alt+W (Option+W)
  // everywhere, since a browser keeps the first two for itself. Caught
  // before the terminal sees the keys.
  const mac = /Mac|iPhone|iPad/.test(navigator.platform);
  function isCloseKey(e: KeyboardEvent): boolean {
    if (e.code !== 'KeyW' || e.repeat) return false;
    if (e.altKey && !e.ctrlKey && !e.metaKey && !e.shiftKey) return true;
    if (mac) return e.metaKey && !e.ctrlKey && !e.altKey && !e.shiftKey;
    return e.ctrlKey && e.shiftKey && !e.altKey && !e.metaKey;
  }

  function onWindowKey(event: KeyboardEvent) {
    if (room === undefined || !isCloseKey(event)) return;
    if (document.querySelector('[role="dialog"]')) return;
    event.preventDefault();
    event.stopPropagation();
    // The browser's tab is left, not closed.
    if (shownFile === BROWSER) showSession(room);
    else if (shownFile) void closeFile(room, shownFile);
    else if (ui.view.kind === 'session' && sessions.includes(ui.view.run)) closeRun(ui.view.run);
  }

  function onkey(event: KeyboardEvent, id: string) {
    if (event.key === 'Delete' || (event.key === 'w' && (event.ctrlKey || event.metaKey))) {
      event.preventDefault();
      closeRun(id);
    }
  }
</script>

<svelte:window onkeydowncapture={onWindowKey} />

{#if sessions.length || files.length || browsing}
  <div class="tabs" role="tablist" aria-label="Room tabs">
    {#each sessions as id (id)}
      {@const run = data.runs[id]}
      {@const active = ui.view.kind === 'session' && ui.view.run === id && !shownFile}
      <div class="tab" class:active class:ended={run && !live(id)}>
        <button
          class="open"
          role="tab"
          aria-selected={active}
          title={`${tooltip(id)}\nClose: ${mac ? '⌘W' : 'Ctrl+Shift+W'} or ${mac ? '⌥W' : 'Alt+W'}`}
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
    {#if browsing}
      {@const active = shownFile === BROWSER}
      <div class="tab fixed" class:active>
        <button
          class="open"
          role="tab"
          aria-selected={active}
          title="The room's browser"
          onclick={() => room !== undefined && showBrowser(room)}
        >
          <Icon name="globe" size={14} />
          <span class="name">Browser</span>
        </button>
      </div>
    {/if}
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
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: flex-end;
    align-self: stretch;
    gap: 2px;
    overflow-x: auto;
    scrollbar-width: none;
  }

  .tab.file {
    min-width: 80px;
    max-width: 200px;
  }

  /* No close button. */
  .tab.fixed .open {
    padding-right: 10px;
  }

  .tab {
    display: flex;
    align-items: center;
    height: 32px;
    max-width: 200px;
    min-width: 80px;
    flex-shrink: 0;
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

  :global(html.phone) {
    .tab {
      height: 44px;
      min-width: auto;
    }

    .close {
      width: 44px;
      opacity: 1;
      margin-right: 0;
    }
  }

  .close:hover {
    background: var(--chrome-hover);
    color: var(--ink);
  }
</style>
