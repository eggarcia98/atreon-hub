<script lang="ts">
  // Every task at a glance: state, and whether an agent or a console is
  // running. Refreshes on navigation and every few seconds while shown.
  import { onDestroy, onMount } from 'svelte';
  import { api, errorMessage, type Task } from './api';
  import { route } from './router.svelte';

  let tasks = $state<Task[]>([]);
  let error = $state('');
  let filter = $state('');
  let timer: ReturnType<typeof setInterval> | undefined;

  const parts = $derived(route.path.split('/').filter(Boolean));
  // The task being viewed: its page, or one of its runs.
  const currentTask = $derived.by(() => {
    if (parts[0] === 'tasks' && parts[1]) return Number(parts[1]);
    if (parts[0] === 'runs' && parts[1]) {
      return tasks.find((t) => t.active_run === parts[1] || t.active_console === parts[1])?.id;
    }
    return undefined;
  });

  const open = (t: Task) => t.state !== 'closed' && t.state !== 'released';
  const shown = $derived.by(() => {
    const q = filter.trim().toLowerCase();
    const match = (t: Task) =>
      !q || t.title.toLowerCase().includes(q) || String(t.id) === q.replace(/^#/, '');
    // Open tasks first, newest first within each group.
    return tasks
      .filter(match)
      .sort((a, b) => Number(open(b)) - Number(open(a)) || b.id - a.id);
  });

  async function load() {
    try {
      tasks = await api.tasks();
      error = '';
    } catch (e) {
      error = errorMessage(e);
    }
  }

  $effect(() => {
    void route.path;
    void load();
  });

  onMount(() => {
    timer = setInterval(() => {
      if (document.visibilityState === 'visible') void load();
    }, 5000);
  });
  onDestroy(() => clearInterval(timer));
</script>

<aside>
  <div class="top">
    <a class="new" href="#/tasks">+ New task</a>
    <input bind:value={filter} placeholder="Filter tasks" aria-label="Filter tasks" />
  </div>
  {#if error}<p class="error small">{error}</p>{/if}
  <ul>
    {#each shown as t (t.id)}
      <li class:current={t.id === currentTask} class:dim={!open(t)}>
        <a href="#/tasks/{t.id}" title="{t.title} ({t.state})">
          <span class="dot {t.state}" aria-hidden="true"></span>
          <span class="id">#{t.id}</span>
          <span class="title">{t.title}</span>
        </a>
        {#if t.active_run || t.active_console}
          <span class="live">
            {#if t.active_run}
              <a href="#/runs/{t.active_run}" title="Agent running: open its terminal">agent</a>
            {/if}
            {#if t.active_console && !t.active_run}
              <a href="#/runs/{t.active_console}" title="Console running">console</a>
            {:else if t.active_console}
              <span class="muted" title="A console is also running">+ console</span>
            {/if}
          </span>
        {/if}
      </li>
    {:else}
      <li class="muted empty">{tasks.length ? 'No match.' : 'No tasks yet.'}</li>
    {/each}
  </ul>
</aside>

<style>
  aside {
    width: 260px;
    flex-shrink: 0;
    border-right: 1px solid var(--border);
    background: var(--surface);
    height: calc(100vh - 49px);
    position: sticky;
    top: 0;
    display: flex;
    flex-direction: column;
  }

  .top {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 12px;
    border-bottom: 1px solid var(--border);
  }

  .new {
    font-weight: 600;
  }

  ul {
    list-style: none;
    margin: 0;
    padding: 4px 0;
    overflow-y: auto;
    flex: 1;
  }

  li {
    padding: 4px 12px;
    border-left: 3px solid transparent;
  }

  li.current {
    border-left-color: var(--accent);
    background: var(--bg);
  }

  li.dim > a {
    opacity: 0.6;
  }

  li > a {
    display: flex;
    align-items: center;
    gap: 6px;
    color: var(--text);
    min-width: 0;
  }

  .id {
    color: var(--muted);
    font-size: 12.5px;
  }

  .title {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    flex-shrink: 0;
    background: var(--muted);
  }

  .dot.ready {
    background: var(--ok);
  }

  .dot.provisioning {
    background: var(--warn);
  }

  .dot.provision_failed {
    background: var(--danger);
  }

  .live {
    display: flex;
    gap: 8px;
    padding-left: 14px;
    font-size: 12px;
  }

  .empty {
    padding: 12px;
  }

  .small {
    font-size: 12.5px;
    padding: 0 12px;
  }
</style>
