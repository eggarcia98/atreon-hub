<script lang="ts">
  // One run's terminal. An agent run shares the screen with the task's
  // console: the agent on top, a manual shell below, split by a draggable
  // divider. A console run opened on its own fills the screen.
  import { onMount } from 'svelte';
  import { api, errorMessage, type Run, type Task } from '../lib/api';
  import ConsolePane from '../lib/ConsolePane.svelte';
  import StateBadge from '../lib/StateBadge.svelte';
  import TerminalView from '../lib/TerminalView.svelte';

  let { id }: { id: string } = $props();

  let run = $state<Run | null>(null);
  let task = $state<Task | null>(null);
  let error = $state('');
  let stopping = $state(false);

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
  // `<task>/<repository>`.
  const anchor = $derived.by(() => {
    const dir = run?.cwd.split('/').filter(Boolean).pop() ?? '';
    return task?.members.some((m) => m.repo_id === dir) ? dir : (task?.members[0]?.repo_id ?? '');
  });

  async function loadTask() {
    if (!run) return;
    try {
      task = await api.task(run.task_id);
    } catch (e) {
      error = errorMessage(e);
    }
  }

  async function load() {
    try {
      run = await api.run(id);
      await loadTask();
    } catch (e) {
      error = errorMessage(e);
    }
  }

  async function stop() {
    const what = run?.console ? 'this console' : 'this run';
    if (!confirm(`Stop ${what}? The program and its child processes will be ended.`)) return;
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

  onMount(load);

  const withConsole = $derived(!!run && !run.console && !!task && layout.console);
</script>

{#if run}
  <div class="bar">
    <a href="#/tasks/{run.task_id}">← Task {run.task_id}{task ? `: ${task.title}` : ''}</a>
    <StateBadge state={run.state} />
    {#if run.console}
      <span class="badge">console</span>
    {:else if run.session_run}
      <span
        class="badge {run.session_run > 1 ? 'warn' : 'ok'}"
        title="Session {run.session_id}"
        >{run.tool ?? ''} · {run.session_run > 1
          ? `continued session (run ${run.session_run})`
          : 'new session'}</span
      >
    {/if}
    <span class="mono muted cwd">{run.cwd}</span>
    {#if !run.console && task}
      <button onclick={toggleConsole}>{layout.console ? 'Hide console' : 'Show console'}</button>
    {/if}
    {#if run.state === 'running' || run.state === 'starting'}
      <button class="danger" disabled={stopping} onclick={stop}>
        {stopping ? 'Stopping…' : 'Stop'}
      </button>
    {/if}
  </div>
  {#if error}<p class="error">{error}</p>{/if}

  <div
    class="split"
    bind:this={split}
    style:grid-template-rows={withConsole ? `${layout.top}fr 7px ${1 - layout.top}fr` : '1fr'}
  >
    <div class="pane">
      {#if run.state === 'interrupted'}
        <p class="error">
          {run.error ?? 'This run was interrupted.'} Its process no longer exists; start a new one from
          the task.
        </p>
      {:else}
        <TerminalView runId={id} onexit={load} edge={withConsole ? 'top' : 'all'} />
      {/if}
    </div>
    {#if withConsole && task}
      <!-- svelte-ignore a11y_no_static_element_interactions -->
      <div class="divider" title="Drag to resize" onpointerdown={drag}></div>
      <div class="pane">
        <ConsolePane {task} {anchor} onchange={loadTask} />
      </div>
    {/if}
  </div>
{:else if error}
  <p class="error">{error}</p>
{:else}
  <p class="muted">Loading…</p>
{/if}

<style>
  .bar {
    display: flex;
    align-items: center;
    gap: 12px;
    margin-bottom: 10px;
  }

  .cwd {
    flex: 1;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .split {
    display: grid;
    /* Window minus the header (49px), the bar and the page padding. */
    height: calc(100vh - 120px);
    min-height: 360px;
  }

  .pane {
    min-height: 0;
    overflow: hidden;
  }

  /* A thin line across one dark surface; the strip around it is the grip. */
  .divider {
    cursor: row-resize;
    position: relative;
    touch-action: none;
    background: var(--term-bg);
  }

  .divider::after {
    content: '';
    position: absolute;
    left: 6px;
    right: 6px;
    top: 2px;
    height: 3px;
    border-radius: 2px;
    background: #4a5361;
    transition: background 0.15s;
  }

  .divider:hover::after {
    background: #5b8ff0;
  }
</style>
