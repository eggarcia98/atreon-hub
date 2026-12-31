<script lang="ts">
  // One run's terminal. An agent run shares the screen with the room's
  // console: the agent on top, a manual shell below, split by a draggable
  // divider. A console run opened on its own fills the screen.
  import { ask } from '../lib/confirm.svelte';
  import { onMount } from 'svelte';
  import { api, errorMessage, newIdempotencyKey, type Run, type Room, type Session } from '../lib/api';
  import BrowserView from '../lib/BrowserView.svelte';
  import ChangesPanel from '../lib/ChangesPanel.svelte';
  import { layout as screen } from '../lib/layout.svelte';
  import ConsolePane from '../lib/ConsolePane.svelte';
  import DeviceView from '../lib/DeviceView.svelte';
  import { refreshSimulator, simulator } from '../lib/devices.svelte';
  import { data, refreshRooms } from '../lib/data.svelte';
  import Icon from '../lib/Icon.svelte';
  import PortsPanel from '../lib/PortsPanel.svelte';
  import { closeDevices, closeTab, go, openDevices, openRoom, ui } from '../lib/router.svelte';
  import StateBadge from '../lib/StateBadge.svelte';
  import {
    canBeLight,
    readTerminalTheme,
    saveTerminalTheme,
    type TerminalTheme,
  } from '../lib/terminalTheme';
  import SessionTabs from '../lib/SessionTabs.svelte';
  import TerminalView from '../lib/TerminalView.svelte';
  import RoomExplorer from '../lib/RoomExplorer.svelte';
  import { dragSplitter } from '../lib/drag';
  import { activeFile, BROWSER, roomFiles, roomTabs, showSession, togglePanel } from '../lib/roomTabs.svelte';

  let { id }: { id: string } = $props();


  let run = $state<Run | null>(null);
  let room = $state<Room | null>(null);
  let error = $state('');
  let stopping = $state(false);
  /** This run's session, when it can be continued from here. */
  let session = $state<Session | null>(null);
  let resuming = $state(false);
  let resumeError = $state('');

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
    const box = split.getBoundingClientRect();
    dragSplitter(
      event,
      'y',
      (_x, y) => {
        layout.top = clamp((y - box.top) / box.height);
      },
      saveLayout,
    );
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
    if (!hint || !switchable || screen.phone) return;
    const timer = setTimeout(() => (hint = false), 12000);
    return () => clearTimeout(timer);
  });

  async function load() {
    try {
      run = await api.run(id);
      data.runs[id] = run;
      void refreshRooms();
      await loadRoom();
      await checkResume();
    } catch (e) {
      error = errorMessage(e);
    }
  }

  // A session cut off by the server (it restarted, so the agent's process
  // is gone and the run is `interrupted`) is continued by itself, once, as
  // the Resume button in the room would. Runs that ended otherwise (the
  // agent exited, or was stopped) only offer the button here.
  async function checkResume() {
    const r = run;
    session = null;
    if (!r || r.console || r.state === 'running' || r.state === 'starting') return;
    let s: Session | undefined;
    try {
      const [sessions, tools] = await Promise.all([api.sessions(r.room_id), api.tools()]);
      s = sessions.find((x) => x.id === r.session_id);
      const tool = tools.find((t) => t.name === s?.tool);
      if (!s || !tool?.available || !tool.supports_resume || !s.native_session_id) return;
    } catch {
      return;
    }
    if (s.last_run && s.last_run.id !== r.id) {
      // Already continued, here or in another window: follow it.
      const next = s.last_run;
      if (r.state === 'interrupted' && (next.state === 'running' || next.state === 'starting')) {
        replaceTab(next.id);
      }
      return;
    }
    session = s;
    if (r.state === 'interrupted') await resume(true);
  }

  /** Continues this run's session in a new run, shown in this tab. */
  async function resume(auto = false) {
    const r = run;
    if (!r || !session || resuming) return;
    if (room?.state !== 'ready' || room.active_run) {
      resumeError = room?.active_run
        ? 'The room already runs an agent.'
        : 'The room is not ready; open it to see why.';
      return;
    }
    resuming = true;
    resumeError = '';
    try {
      // One key per interrupted run, so two windows resume it only once.
      const key = auto ? `resume-after-${r.id}` : newIdempotencyKey();
      const next = await api.resume(r.room_id, session, agentInstructions(), key);
      void refreshRooms();
      replaceTab(next.id);
    } catch (e) {
      resumeError = errorMessage(e);
    } finally {
      resuming = false;
    }
  }

  function replaceTab(next: string) {
    if (ui.tabs.includes(id)) closeTab(id, next);
    else go(`/runs/${next}`);
  }

  const sentence = (s: string) => `${s.charAt(0).toUpperCase()}${s.slice(1).replace(/\.?$/, '.')}`;

  /** As set in the room window (remembered in this browser). */
  function agentInstructions(): boolean {
    try {
      return localStorage.getItem('atreon.agentInstructions') !== 'off';
    } catch {
      return true;
    }
  }

  // The room's runs that are still going: this one and its console.
  const live = $derived(
    [
      run && (run.state === 'running' || run.state === 'starting') ? id : null,
      room?.active_run ?? null,
      room?.active_console ?? null,
    ].filter((r, i, all): r is string => !!r && all.indexOf(r) === i),
  );

  /** Stops the session as a whole: the agent and the console together. */
  async function stop() {
    const ok = await ask(
      'Stop this session? The agent, the console and their child processes will be ended.',
      { confirmLabel: 'Stop', danger: true },
    );
    if (!ok) return;
    stopping = true;
    error = '';
    try {
      const roomId = run!.room_id;
      const results = await Promise.allSettled(live.map((r) => api.stopRun(r)));
      const failed = results.find((r) => r.status === 'rejected');
      if (failed) {
        error = errorMessage((failed as PromiseRejectedResult).reason);
        run = await api.run(id);
        data.runs[id] = run;
        await loadRoom();
        return;
      }
      // The session is over: close its tabs (and with them every terminal
      // connection) and show the room window, where the room can be closed.
      const ended = ui.tabs.filter((t) => t === id || live.includes(t) || data.runs[t]?.room_id === roomId);
      for (const t of ended) closeTab(t);
      if (ui.view.kind === 'session') go('/');
      await refreshRooms();
      openRoom(roomId);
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
    void refreshSimulator();
  });

  type PhonePane = 'terminal' | 'console' | 'changes' | 'files' | 'ports';
  let phonePane = $state<PhonePane>('terminal');
  const visiblePane = $derived(screen.phone ? (shownFile ? 'editor' : phonePane) : null);
  // A phone's simulated device covers the screen, over the pane shown, which
  // is there again on leaving.
  const devicesOpen = $derived(screen.phone && ui.devices && simulator.enabled && !!room);
  const withConsole = $derived(!!run && !run.console && !!room && !screen.phone && layout.console);
  let visitedConsole = $state(false);

  function selectPane(pane: PhonePane) {
    if (!run) return;
    showSession(run.room_id);
    phonePane = pane;
    if (pane === 'console') visitedConsole = true;
  }

  function toggleExplorer() {
    if (screen.phone) selectPane(visiblePane === 'files' ? 'terminal' : 'files');
    else togglePanel();
  }
</script>

{#if run}
  <div
    class="session"
    role="presentation"
    inert={devicesOpen}
    onpointermovecapture={() => seen()}
    onpointerdowncapture={() => seen()}
    onwheelcapture={() => seen()}
    onkeydowncapture={() => seen()}
  >
    <div class="bar">
      <SessionTabs onrun={() => { if (screen.phone) phonePane = 'terminal'; }} />
      {#if run.state !== 'running' && run.state !== 'starting'}<StateBadge state={run.state} />{/if}
      {#if session && run.state !== 'interrupted' && !room?.active_run}
        <button class="small" disabled={resuming} onclick={() => resume()} title="Continue this conversation">
          <Icon name="play" size={12} />{resuming ? 'Resuming…' : 'Resume'}
        </button>
      {/if}
      <div class="actions">
        <button class="icon" title="Room details: {room?.title ?? `room ${run.room_id}`}" aria-label="Room details" onclick={() => openRoom(run!.room_id)}>
          <Icon name="settings" />
        </button>
        {#if room}
          <button
            class="icon"
            class:on={screen.phone ? visiblePane === 'files' : roomTabs.panel.open}
            aria-pressed={screen.phone ? visiblePane === 'files' : roomTabs.panel.open}
            title="Explorer"
            aria-label="Explorer"
            onclick={toggleExplorer}
          >
            <Icon name="panel-right" />
          </button>
        {/if}
        {#if !screen.phone && !run.console && room}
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
              class:pointed={hint && !screen.phone}
              title={theme === 'light' ? 'Dark terminal' : 'Light terminal'}
              aria-label="Switch terminal colours"
              aria-describedby={hint && !screen.phone ? 'theme-hint' : undefined}
              onclick={toggleTheme}
            >
              <Icon name={theme === 'light' ? 'moon' : 'sun'} />
            </button>
            {#if hint && !screen.phone}
              <div class="hint" id="theme-hint" role="note">
                <p>
                  Switch the terminal between dark and light here. OpenCode always stays dark.
                </p>
                <button class="link small" onclick={dismissHint}>Got it</button>
              </div>
            {/if}
          </span>
        {/if}
        {#if live.length}
          <span class="divider-v" aria-hidden="true"></span>
          <button class="danger small" disabled={stopping} onclick={stop} title="Stop the agent and the console">
            <Icon name="stop" size={14} />{stopping ? 'Stopping…' : 'Stop'}
          </button>
        {/if}
      </div>
    </div>
    {#if screen.phone}
      <nav class="pane-tabs" aria-label="Session panes">
        <button aria-pressed={visiblePane === 'terminal'} onclick={() => selectPane('terminal')}>{run.console ? 'Console' : 'Agent'}</button>
        {#if room && !run.console}
          <button aria-pressed={visiblePane === 'console'} onclick={() => selectPane('console')}>Console</button>
        {/if}
        {#if room}
          <button aria-pressed={visiblePane === 'changes' || (visiblePane === 'editor' && !!shownFile?.startsWith('diff:'))} onclick={() => selectPane('changes')}>Changes</button>
          <button aria-pressed={visiblePane === 'ports'} onclick={() => selectPane('ports')}>Ports</button>
          {#if simulator.enabled}
            <button aria-pressed={devicesOpen} onclick={openDevices}>Devices</button>
          {/if}
        {/if}
      </nav>
    {/if}
    {#if error}<p class="error">{error}</p>{/if}

    <div class="work">
    <div
      class="split {theme}"
      class:phone-hidden={visiblePane === 'changes' || visiblePane === 'files' || visiblePane === 'ports'}
      bind:this={split}
      style:grid-template-rows={withConsole ? `${layout.top}fr 9px ${1 - layout.top}fr` : '1fr'}
    >
      <div class="pane top" class:phone-hidden={visiblePane === 'console'}>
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
        {#if shownFile === BROWSER}
          {#key run.room_id}<BrowserView room={run.room_id} />{/key}
        {/if}
        <div class="term" class:covered={!!shownFile}>
        {#if run.state === 'interrupted'}
          <div class="gone">
            {#if resuming}
              <span class="spinner"></span>
              <p>The connection to this session was lost. Resuming the conversation…</p>
            {:else}
              <Icon name="alert-circle" size={18} />
              <p>
                {sentence(run.error ?? 'This run was interrupted')} Its process no longer exists{session
                  ? '; resume the conversation to continue it.'
                  : '; start a new one from the room.'}
              </p>
              {#if resumeError}<p class="error">{resumeError}</p>{/if}
              <div class="row">
                {#if session}
                  <button class="primary" onclick={() => resume()}><Icon name="play" size={12} />Resume</button>
                {/if}
                <button onclick={() => openRoom(run!.room_id)}>Open room</button>
              </div>
            {/if}
          </div>
        {:else}
          <TerminalView runId={id} agentInput={!run.console} active={!screen.phone || (visiblePane === 'terminal' && !devicesOpen)} onexit={load} ongone={load} edge={withConsole ? 'top' : 'all'} {theme} />
        {/if}
        </div>
      </div>
      {#if withConsole}
        <!-- svelte-ignore a11y_no_static_element_interactions -->
        <div class="divider" title="Drag to resize" onpointerdown={drag}></div>
      {/if}
      {#if room && !run.console && (withConsole || (screen.phone && visitedConsole))}
        <div class="pane" class:phone-hidden={screen.phone && visiblePane !== 'console'}>
          <ConsolePane
            {room}
            {anchor}
            active={!screen.phone || (visiblePane === 'console' && !devicesOpen)}
            {theme}
            autostart={run.state === 'running' || run.state === 'starting'}
            onchange={loadRoom}
          />
        </div>
      {/if}
    </div>
    {#if room && visiblePane === 'changes'}
      <section class="phone-panel" aria-label="Room changes"><ChangesPanel {room} /></section>
    {/if}
    {#if room && visiblePane === 'ports'}
      <div class="phone-panel"><PortsPanel room={room.id} standalone /></div>
    {/if}
    {#if room && ((!screen.phone && roomTabs.panel.open) || visiblePane === 'files')}
      <RoomExplorer {room} phone={screen.phone} onclose={toggleExplorer} />
    {/if}
    </div>
  </div>
  {#if devicesOpen && room}
    {#key room.id}<DeviceView room={room.id} phone onleave={closeDevices} />{/key}
  {/if}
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
    gap: 8px;
    height: 40px;
    margin: 0 -14px 10px;
    padding: 0 10px;
    flex-shrink: 0;
    background: var(--chrome);
    border-bottom: 1px solid var(--line);
  }

  .actions {
    flex-shrink: 0;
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

  .gone .row {
    display: flex;
    gap: 8px;
  }

  .gone p {
    max-width: 52ch;
  }

  .pane-tabs {
    display: flex;
    padding-inline: 2px;
    margin-bottom: 4px;
    border-bottom: 1px solid var(--line);
  }

  .pane-tabs button {
    flex: 1;
    padding-inline: 6px;
    border: 0;
    border-bottom: 2px solid transparent;
    border-radius: 0;
    background: transparent;
    box-shadow: none;
    color: var(--ink-2);
    font-size: var(--fs-sm);
  }

  .pane-tabs button[aria-pressed='true'] {
    border-bottom-color: var(--accent);
    color: var(--ink);
  }

  .phone-hidden {
    display: none;
  }

  .phone-panel {
    flex: 1;
    min-width: 0;
    overflow: auto;
  }

  :global(html.phone) {
    .session {
      height: max(0px, calc(100% - var(--keyboard, 0px)));
      padding: 0 6px 6px;
    }

    .bar {
      height: auto;
      min-height: 44px;
      margin: 0 -6px 4px;
      padding: 0 4px;
      gap: 4px;
    }

    .divider-v {
      display: none;
    }
  }

  .pad {
    padding: 24px;
  }
</style>
