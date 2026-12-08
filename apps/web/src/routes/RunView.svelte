<script lang="ts">
  // One run's terminal. An agent run shares the screen with the room's
  // console: the agent on top, a manual shell below, split by a draggable
  // divider. A console run opened on its own fills the screen.
  import { ask } from '../lib/confirm.svelte';
  import { onMount } from 'svelte';
  import { api, errorMessage, type Run, type Room } from '../lib/api';
  import AgentIcon from '../lib/AgentIcon.svelte';
  import ConsolePane from '../lib/ConsolePane.svelte';
  import { data, refreshRooms } from '../lib/data.svelte';
  import Icon from '../lib/Icon.svelte';
  import { openRoom } from '../lib/router.svelte';
  import StateBadge from '../lib/StateBadge.svelte';
  import {
    canBeLight,
    readTerminalTheme,
    saveTerminalTheme,
    type TerminalTheme,
  } from '../lib/terminalTheme';
  import TerminalView from '../lib/TerminalView.svelte';
  import RoomExplorer from '../lib/RoomExplorer.svelte';
  import { activeFile, roomFiles, roomTabs, togglePanel } from '../lib/roomTabs.svelte';

  let { id }: { id: string } = $props();


  let run = $state<Run | null>(null);
  let room = $state<Room | null>(null);
  let error = $state('');
  let stopping = $state(false);

  // A file tab of the room shown in place of the terminal; the terminal
  // stays connected underneath.
  const files = $derived(roomFiles(run?.room_id));
  const shownFile = $derived(activeFile(run?.room_id));

  // Split layout, remembered in this browser only.
  const LAYOUT_KEY = 'atreon.runLayout';
  type Layout = { console: boolean; top: number };
  function readLayout(): Layout {
    try {
      const saved = JSON.parse(localStorage.getItem(LAYOUT_KEY) ?? 'null');
      if (saved && typeof saved.console === 'boolean' && typeof saved.top === 'number') {
        return { console: saved.console, top: clamp(saved.top) };
      }
    } catch {
      // Storage unavailable or unreadable.
    }
    return { console: true, top: 0.8 };
  }
  const clamp = (top: number) => Math.min(0.9, Math.max(0.3, top));
  let layout = $state(readLayout());
  function saveLayout() {
    try {
      localStorage.setItem(LAYOUT_KEY, JSON.stringify(layout));
    } catch {
      // The layout lasts until reload.
    }
  }

  let split: HTMLDivElement | undefined = $state();
  function drag(event: PointerEvent) {
    if (!split) return;
    const divider = event.currentTarget as HTMLElement;
    divider.setPointerCapture(event.pointerId);
    const box = split.getBoundingClientRect();
    const move = (e: PointerEvent) => {
      layout.top = clamp((e.clientY - box.top) / box.height);
    };
    const up = () => {
      divider.removeEventListener('pointermove', move);
      divider.removeEventListener('pointerup', up);
      saveLayout();
    };
    divider.addEventListener('pointermove', move);
    divider.addEventListener('pointerup', up);
  }

  function toggleConsole() {
    layout.console = !layout.console;
    saveLayout();
  }

  // The console opens in the agent's worktree: the run's directory is
  // `<room>/<repository>`.
  const anchor = $derived.by(() => {
    const dir = run?.cwd.split('/').filter(Boolean).pop() ?? '';
    return room?.members.some((m) => m.repo_id === dir) ? dir : (room?.members[0]?.repo_id ?? '');
  });

  async function loadRoom() {
    if (!run) return;
    try {
      room = await api.room(run.room_id);
    } catch (e) {
      error = errorMessage(e);
    }
  }

  let chosen = $state<TerminalTheme>(readTerminalTheme());
  // OpenCode is always dark; the switch is hidden for it.
  const switchable = $derived(canBeLight(run?.tool));
  const theme = $derived<TerminalTheme>(switchable ? chosen : 'dark');
  function toggleTheme() {
    chosen = chosen === 'light' ? 'dark' : 'light';
    saveTerminalTheme(chosen);
    dismissHint();
  }

  // A temporary pointer to the colour switch, shown on opening a session
  // until the operator uses the switch or dismisses it. It hides itself
  // after a few seconds each time.
  const HINT_KEY = 'atreon.terminalColoursHint';
  function hintSeen(): boolean {
    try {
      return localStorage.getItem(HINT_KEY) === 'seen';
    } catch {
      return true;
    }
  }
  let hint = $state(!hintSeen());
  function dismissHint() {
    hint = false;
    try {
      localStorage.setItem(HINT_KEY, 'seen');
    } catch {
      // Shown again next time.
    }
  }
  $effect(() => {
    if (!hint || !switchable) return;
    const timer = setTimeout(() => (hint = false), 12000);
    return () => clearTimeout(timer);
  });

  async function load() {
    try {
      run = await api.run(id);
      data.runs[id] = run;
      void refreshRooms();
      await loadRoom();
    } catch (e) {
      error = errorMessage(e);
    }
  }

  async function stop() {
    const what = run?.console ? 'this console' : 'this run';
    const ok = await ask(`Stop ${what}? The program and its child processes will be ended.`, {
      confirmLabel: 'Stop',
      danger: true,
    });
    if (!ok) return;
    stopping = true;
    error = '';
    try {
      run = await api.stopRun(id);
    } catch (e) {
      error = errorMessage(e);
    } finally {
      stopping = false;
    }
  }

  // Finished work waits for review (amber in the room list) until the
  // operator opens the session or interacts with it: pointer, wheel or keys.
  // Only runs shown as waiting are reported, at most once a second.
  let lastSeen = 0;
  function seen(force = false) {
    const now = Date.now();
    if (!force && now - lastSeen < 1000) return;
    const shown = [id, room?.active_console].filter((r): r is string => !!r);
    for (const r of shown) {
      if (!force && data.activity[r] !== 'waiting') continue;
      lastSeen = now;
      if (data.activity[r] === 'waiting') data.activity[r] = 'idle';
      api.runSeen(r).catch(() => {
        // The run has ended; nothing waits for review.
      });
    }
  }

  onMount(() => {
    seen(true);
    void load();
  });

  const withConsole = $derived(!!run && !run.console && !!room && layout.console);
</script>

{#if run}
  <div
    class="session"
    role="presentation"
    onpointermovecapture={() => seen()}
    onpointerdowncapture={() => seen()}
    onwheelcapture={() => seen()}
    onkeydowncapture={() => seen()}
  >
    <div class="bar">
      <div class="who">
        {#if run.console}
          <span class="glyph"><Icon name="terminal" size={18} /></span>
        {:else if run.tool}
          <AgentIcon tool={run.tool} size={18} />
        {/if}
        <button class="title" onclick={() => openRoom(run!.room_id)} title="Open room {run.room_id} · {run.cwd}">
          {room?.title ?? `Room ${run.room_id}`}
        </button>
        <span class="id">#{run.room_id}</span>
        <StateBadge state={run.state} />
        {#if run.console}
          <span class="muted small">Console</span>
        {:else if run.session_run && run.session_run > 1}
          <span class="continued" title="Continues an earlier conversation (run {run.session_run} of this session)">
            <Icon name="resume" size={14} label="Continued conversation" />
          </span>
        {/if}
      </div>
      <div class="actions">
        <button class="icon" title="Room details" aria-label="Room details" onclick={() => openRoom(run!.room_id)}>
          <Icon name="list" />
        </button>
        {#if room}
          <button
            class="icon"
            class:on={roomTabs.panel.open}
            aria-pressed={roomTabs.panel.open}
            title={roomTabs.panel.open ? 'Hide the explorer' : 'Show the explorer'}
            aria-label="Explorer"
            onclick={togglePanel}
          >
            <Icon name="panel-right" />
          </button>
        {/if}
        {#if !run.console && room}
          <button
            class="icon"
            class:on={layout.console}
            aria-pressed={layout.console}
            title={layout.console ? 'Hide the console' : 'Show the console'}
            aria-label="Console"
            onclick={toggleConsole}
          >
            <Icon name="panel-bottom" />
          </button>
        {/if}
        {#if switchable}
          <span class="anchor">
            <button
              class="icon"
              class:pointed={hint}
              title={theme === 'light' ? 'Dark terminal' : 'Light terminal'}
              aria-label="Switch terminal colours"
              aria-describedby={hint ? 'theme-hint' : undefined}
              onclick={toggleTheme}
            >
              <Icon name={theme === 'light' ? 'moon' : 'sun'} />
            </button>
            {#if hint}
              <div class="hint" id="theme-hint" role="note">
                <p>
                  Switch the terminal between dark and light here. OpenCode always stays dark.
                </p>
                <button class="link small" onclick={dismissHint}>Got it</button>
              </div>
            {/if}
          </span>
        {/if}
        {#if run.state === 'running' || run.state === 'starting'}
          <span class="divider-v" aria-hidden="true"></span>
          <button class="danger small" disabled={stopping} onclick={stop}>
            <Icon name="stop" size={14} />{stopping ? 'Stopping…' : 'Stop'}
          </button>
        {/if}
      </div>
    </div>
    {#if error}<p class="error">{error}</p>{/if}

    <div class="work">
    <div
      class="split {theme}"
      bind:this={split}
      style:grid-template-rows={withConsole ? `${layout.top}fr 9px ${1 - layout.top}fr` : '1fr'}
    >
      <div class="pane top">
        {#if files.length}
          <!-- Loaded on first use: the editor is the largest part of the UI. -->
          {#await Promise.all([import('../lib/FileTab.svelte'), import('../lib/DiffTab.svelte')]) then [{ default: FileTab }, { default: DiffTab }]}
            {#each files as path (path)}
              {#if path.startsWith('diff:')}
                {#if room}<DiffTab tabKey={path} {room} active={shownFile === path} />{/if}
              {:else}
                <FileTab {path} active={shownFile === path} />
              {/if}
            {/each}
          {/await}
        {/if}
        <div class="term" class:covered={!!shownFile}>
        {#if run.state === 'interrupted'}
          <div class="gone">
            <Icon name="alert-circle" size={18} />
            <p>
              {run.error ?? 'This run was interrupted.'} Its process no longer exists; start a new one
              from the room.
            </p>
            <button onclick={() => openRoom(run!.room_id)}>Open room</button>
          </div>
        {:else}
          <TerminalView runId={id} onexit={load} edge={withConsole ? 'top' : 'all'} {theme} />
        {/if}
        </div>
      </div>
      {#if withConsole && room}
        <!-- svelte-ignore a11y_no_static_element_interactions -->
        <div class="divider" title="Drag to resize" onpointerdown={drag}></div>
        <div class="pane">
          <ConsolePane {room} {anchor} {theme} onchange={loadRoom} />
        </div>
      {/if}
    </div>
    {#if room && roomTabs.panel.open}
      <RoomExplorer {room} />
    {/if}
    </div>
  </div>
{:else if error}
  <p class="error pad">{error}</p>
{:else}
  <p class="muted pad">Loading…</p>
{/if}

<style>
  .session {
    height: 100%;
    display: flex;
    flex-direction: column;
    padding: 0 14px 14px;
  }

  /* Above the terminal, so the hint is never covered by it. */
  .bar {
    position: relative;
    z-index: 10;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    height: 48px;
    flex-shrink: 0;
  }

  .who {
    display: flex;
    align-items: center;
    gap: 10px;
    min-width: 0;
  }

  .glyph {
    color: var(--ink-3);
  }

  .title {
    height: auto;
    padding: 0;
    border: none;
    background: none;
    box-shadow: none;
    font-size: var(--fs-md);
    font-weight: 600;
    color: var(--ink);
    overflow: hidden;
    text-overflow: ellipsis;
    min-width: 0;
    display: block;
  }

  .title:hover {
    background: none;
    text-decoration: underline;
    text-underline-offset: 3px;
  }

  .id {
    color: var(--ink-3);
  }

  .continued {
    color: var(--ink-3);
    display: inline-flex;
  }

  .actions {
    display: flex;
    align-items: center;
    gap: 2px;
  }

  .actions .icon.on {
    color: var(--accent);
  }

  .anchor {
    position: relative;
    display: inline-flex;
  }

  .icon.pointed {
    color: var(--accent);
    background: var(--accent-soft);
  }

  /* The hint hangs under the switch, its arrow pointing at it. */
  .hint {
    position: absolute;
    top: calc(100% + 10px);
    right: -8px;
    z-index: 5;
    width: 260px;
    display: flex;
    flex-direction: column;
    align-items: flex-end;
    gap: 6px;
    padding: 10px 12px;
    border-radius: var(--r-md);
    background: var(--ink);
    color: oklch(0.96 0.004 95);
    font-size: var(--fs-sm);
    box-shadow: var(--shadow-pop);
    animation: hint-in 220ms var(--ease-out);
  }

  .hint::before {
    content: '';
    position: absolute;
    top: -5px;
    right: 17px;
    width: 10px;
    height: 10px;
    background: var(--ink);
    transform: rotate(45deg);
    border-radius: 2px;
  }

  .hint p {
    align-self: stretch;
  }

  .hint .link {
    color: oklch(0.82 0.06 195);
  }

  @keyframes hint-in {
    from {
      opacity: 0;
      transform: translateY(-4px);
    }
  }

  .divider-v {
    width: 1px;
    height: 18px;
    background: var(--line);
    margin: 0 8px;
  }

  .work {
    flex: 1;
    min-height: 0;
    display: flex;
    gap: 10px;
  }

  .split {
    flex: 1;
    min-width: 0;
    min-height: 0;
    display: grid;
  }

  .pane.top {
    position: relative;
  }

  .term {
    height: 100%;
  }

  /* Hidden, not removed: the terminal keeps its connection and size. */
  .term.covered {
    visibility: hidden;
  }

  .pane {
    min-height: 0;
    overflow: hidden;
  }

  /* A seam across one surface; the strip around it is the grip. */
  .divider {
    cursor: row-resize;
    position: relative;
    touch-action: none;
    border-left: 1px solid var(--line);
    border-right: 1px solid var(--line);
  }

  .split.light .divider {
    background: #fdfdfb;
  }

  .split.dark .divider {
    background: #1f2227;
    border-color: #1f2227;
  }

  .divider::after {
    content: '';
    position: absolute;
    left: 12px;
    right: 12px;
    top: 4px;
    height: 1px;
    background: var(--line-strong);
    transition: background 120ms;
  }

  .split.dark .divider::after {
    background: #3a4049;
  }

  .divider:hover::after {
    background: var(--accent);
    height: 2px;
    top: 3.5px;
  }

  .gone {
    height: 100%;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 12px;
    padding: 24px;
    text-align: center;
    color: var(--ink-2);
    border: 1px dashed var(--line-strong);
    border-radius: var(--r-lg);
  }

  .gone p {
    max-width: 52ch;
  }

  .pad {
    padding: 24px;
  }
</style>
