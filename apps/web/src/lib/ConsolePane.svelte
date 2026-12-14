<script lang="ts">
  // The room's console: a manual shell beside the agent, in the agent's
  // worktree. It opens by itself when the pane is shown beside a running
  // agent; beside an ended one it waits for the operator, so viewing an old
  // session never starts a shell that keeps the room from closing. Any
  // client attaches to the running one. Type `exit` to end it.
  import { onMount } from 'svelte';
  import { api, ApiError, errorMessage, newIdempotencyKey, type Room } from './api';
  import type { TerminalTheme } from './terminalTheme';
  import { layout } from './layout.svelte';
  import TerminalView from './TerminalView.svelte';

  let {
    room,
    anchor,
    theme = 'dark',
    autostart = true,
    active = true,
    onchange,
  }: {
    room: Room;
    anchor: string;
    theme?: TerminalTheme;
    /** Open a console when the pane is shown and none runs. */
    autostart?: boolean;
    active?: boolean;
    onchange: () => Promise<void>;
  } = $props();

  // svelte-ignore state_referenced_locally
  let runId = $state<string | null>(room.active_console);
  // The worktree the running console is in (the last part of its cwd).
  let runAnchor = $state('');
  let busy = $state(false);
  let error = $state('');
  let ended = $state(false);

  // Follow a console opened elsewhere (another client or run view).
  $effect(() => {
    if (room.active_console && room.active_console !== runId) {
      runId = room.active_console;
      ended = false;
    }
  });
  $effect(() => {
    const id = runId;
    if (!id) return;
    api
      .run(id)
      .then((r) => {
        if (runId === id) runAnchor = r.cwd.split('/').filter(Boolean).pop() ?? '';
      })
      .catch(() => {});
  });

  async function open() {
    if (busy || room.state !== 'ready' || !anchor) return;
    busy = true;
    error = '';
    try {
      const run = await api.openConsole(room.id, anchor, newIdempotencyKey());
      runId = run.id;
      runAnchor = anchor;
      ended = false;
    } catch (e) {
      // Another client opened one at the same moment: attach to it.
      if (!(e instanceof ApiError && e.status === 409)) error = errorMessage(e);
    } finally {
      busy = false;
      await onchange();
    }
  }

  /** Ends the console in another worktree and opens one in the agent's. */
  async function move() {
    if (!runId) return;
    busy = true;
    try {
      await api.stopRun(runId);
      runId = null;
    } catch (e) {
      error = errorMessage(e);
    } finally {
      busy = false;
    }
    await open();
  }

  async function exited() {
    ended = true;
    await onchange();
  }

  onMount(() => {
    if (!runId && autostart) void open();
  });
</script>

<div class="pane">
  {#if runId && !ended}
    {#key runId}
      <TerminalView {runId} onexit={exited} autofocus={false} edge={layout.phone ? 'all' : 'bottom'} {theme} {active} />
    {/key}
    {#if runAnchor && runAnchor !== anchor}
      <div class="note {theme}">
        Console in {runAnchor}
        <button class="link" disabled={busy} onclick={move}>Move to {anchor}</button>
      </div>
    {/if}
  {:else}
    <div class="idle {theme}">
      {#if error}
        <span class="error">{error}</span>
      {:else if room.state !== 'ready'}
        The console opens while the room is ready.
      {:else if busy}
        Opening the console…
      {:else}
        {ended ? 'Console ended.' : 'No console.'}
      {/if}
      {#if room.state === 'ready' && !busy}
        <button class="link" onclick={open}>{ended ? 'Open again' : 'Open console'}</button>
      {/if}
    </div>
  {/if}
</div>

<style>
  .pane {
    height: 100%;
    position: relative;
  }

  .idle {
    height: 100%;
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 0 14px;
    border: 1px solid var(--line);
    border-top: none;
    border-radius: 0 0 var(--r-lg) var(--r-lg);
    font-size: var(--fs-sm);
  }

  .idle.light {
    background: #fdfdfb;
    color: var(--ink-3);
  }

  .idle.dark {
    background: #1f2227;
    border-color: #1f2227;
    color: #9aa1ab;
  }

  .note {
    position: absolute;
    bottom: 8px;
    right: 12px;
    display: flex;
    gap: 8px;
    align-items: center;
    height: 24px;
    padding: 0 10px;
    font-size: var(--fs-sm);
    border-radius: 999px;
  }

  .note.light {
    color: var(--ink-2);
    background: oklch(1 0 0 / 92%);
    border: 1px solid var(--line);
  }

  .note.dark {
    color: #b9bfc8;
    background: rgb(31 34 39 / 92%);
    border: 1px solid #353a42;
  }

  .link {
    font-size: var(--fs-sm);
  }
</style>
