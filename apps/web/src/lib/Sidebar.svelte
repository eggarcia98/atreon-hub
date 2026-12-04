<script lang="ts">
  // The app's left panel: instance, the three places (overview,
  // repositories, agents) and every task. A task opens in the task window;
  // its live agent or console opens as a session tab.
  import type { Instance, Task } from './api';
  import AgentIcon from './AgentIcon.svelte';
  import { data, ensureRun, isOpen } from './data.svelte';
  import Icon, { type IconName } from './Icon.svelte';
  import { go, openSession, openTask, ui } from './router.svelte';
  import StateBadge from './StateBadge.svelte';

  let { instance, ondisconnect }: { instance: Instance; ondisconnect: () => void } = $props();

  let filter = $state('');
  let search: HTMLInputElement | undefined = $state();

  const shortcut = /Mac|iPhone|iPad/.test(navigator.platform) ? '⌘K' : 'Ctrl K';

  // Ctrl+K (Cmd+K on macOS) jumps to the task search, as in desktop apps.
  function onkey(event: KeyboardEvent) {
    if (event.key.toLowerCase() === 'k' && (event.ctrlKey || event.metaKey)) {
      event.preventDefault();
      search?.focus();
      search?.select();
    } else if (event.key === 'Escape' && document.activeElement === search) {
      filter = '';
      search?.blur();
    }
  }
  let showClosed = $state(false);

  const places: { kind: 'home' | 'repositories' | 'agents'; label: string; icon: IconName; path: string }[] = [
    { kind: 'home', label: 'Overview', icon: 'home', path: '/' },
    { kind: 'repositories', label: 'Repositories', icon: 'repos', path: '/repositories' },
    { kind: 'agents', label: 'Agents', icon: 'agents', path: '/agents' },
  ];

  const matches = $derived.by(() => {
    const q = filter.trim().toLowerCase().replace(/^#/, '');
    const all = [...data.tasks].sort((a, b) => b.id - a.id);
    return q ? all.filter((t) => t.title.toLowerCase().includes(q) || String(t.id) === q) : all;
  });
  const open = $derived(matches.filter(isOpen));
  const closed = $derived(matches.filter((t) => !isOpen(t)));

  // The task in view: the one inspected, else the one whose session is shown.
  const current = $derived.by(() => {
    if (ui.inspect !== null) return ui.inspect;
    if (ui.view.kind === 'session') {
      const run = ui.view.run;
      return data.runs[run]?.task_id ?? data.tasks.find((t) => t.active_run === run || t.active_console === run)?.id;
    }
    return undefined;
  });

  const production = $derived(instance.name === 'prod');
</script>

{#snippet taskRow(t: Task)}
  {@const agent = ensureRun(t.active_run)}
  <li class:current={t.id === current} class:dim={!isOpen(t)}>
    <button class="task" onclick={() => openTask(t.id)} title="{t.title} · #{t.id}">
      <StateBadge state={t.state} dot />
      <span class="title">{t.title}</span>
      <span class="id">{t.id}</span>
    </button>
    {#if t.active_run}
      <button
        class="live"
        onclick={() => openSession(t.active_run!)}
        title="Agent running: open its session"
        aria-label="Open the running agent of task {t.id}"
      >
        {#if agent?.tool}<AgentIcon tool={agent.tool} size={14} />{:else}<Icon name="terminal" size={14} />{/if}
        <span class="pulse" aria-hidden="true"></span>
      </button>
    {:else if t.active_console}
      <button
        class="live"
        onclick={() => openSession(t.active_console!)}
        title="Console open: show it"
        aria-label="Open the console of task {t.id}"
      >
        <Icon name="terminal" size={14} />
      </button>
    {/if}
  </li>
{/snippet}

<svelte:window onkeydown={onkey} />

<aside>
  <header>
    <div class="brand">
      <span class="mark" class:production aria-hidden="true"></span>
      <div class="names">
        <strong>Atreon</strong>
        <span class="instance" title="Instance {instance.id}">{instance.name} · {instance.version}</span>
      </div>
    </div>
  </header>

  <nav aria-label="Places">
    {#each places as p (p.kind)}
      <button
        class="place"
        class:active={ui.view.kind === p.kind}
        aria-current={ui.view.kind === p.kind ? 'page' : undefined}
        onclick={() => go(p.path)}
      >
        <Icon name={p.icon} />
        {p.label}
      </button>
    {/each}
  </nav>

  <div class="section">
    <span>Tasks</span>
    <button class="icon" title="New task" aria-label="New task" onclick={() => (ui.newTask = true)}>
      <Icon name="plus" />
    </button>
  </div>
  <label class="search">
    <Icon name="search" size={14} />
    <input
      bind:this={search}
      bind:value={filter}
      placeholder="Find a task"
      aria-label="Find a task"
      title="Find a task ({shortcut})"
    />
    <kbd aria-hidden="true">{shortcut}</kbd>
  </label>

  <div class="list">
    {#if data.error}<p class="error small note">{data.error}</p>{/if}
    <ul>
      {#each open as t (t.id)}
        {@render taskRow(t)}
      {:else}
        {#if data.loaded && closed.length === 0}
          <li class="note">
            {#if data.tasks.length}No task matches.{:else}No tasks yet.
              <button class="link" onclick={() => (ui.newTask = true)}>Create one</button>{/if}
          </li>
        {/if}
      {/each}
    </ul>
    {#if closed.length}
      <button class="group" onclick={() => (showClosed = !showClosed)} aria-expanded={showClosed}>
        <Icon name={showClosed ? 'chevron-down' : 'chevron-right'} size={14} />
        Closed
        <span class="count">{closed.length}</span>
      </button>
      {#if showClosed || filter.trim()}
        <ul>
          {#each closed as t (t.id)}{@render taskRow(t)}{/each}
        </ul>
      {/if}
    {/if}
  </div>

  <footer>
    <button class="ghost disconnect" onclick={ondisconnect} title="Forget this browser's token">
      <Icon name="log-out" size={15} />
      Disconnect
    </button>
  </footer>
</aside>

<style>
  aside {
    background: var(--chrome);
    border-right: 1px solid var(--line);
    display: flex;
    flex-direction: column;
    min-height: 0;
    user-select: none;
  }

  header {
    padding: 14px 14px 10px;
  }

  .brand {
    display: flex;
    align-items: center;
    gap: 10px;
  }

  /* The instance mark: production in the accent, any other instance in amber. */
  .mark {
    width: 22px;
    height: 22px;
    border-radius: var(--r-sm);
    background: var(--warn-dot);
    box-shadow: inset 0 0 0 1px oklch(0 0 0 / 8%);
    position: relative;
  }

  .mark::after {
    content: '';
    position: absolute;
    inset: 6px 6px 0;
    border-radius: 3px 3px 0 0;
    background: var(--chrome);
  }

  .mark.production {
    background: var(--accent);
  }

  .names {
    display: flex;
    flex-direction: column;
    line-height: 1.2;
  }

  .names strong {
    font-size: var(--fs-md);
    letter-spacing: -0.01em;
  }

  .instance {
    font-size: var(--fs-xs);
    color: var(--ink-3);
  }

  nav {
    display: flex;
    flex-direction: column;
    gap: 1px;
    padding: 4px 8px 8px;
  }

  .place {
    justify-content: flex-start;
    gap: 10px;
    height: 30px;
    padding: 0 8px;
    border-color: transparent;
    background: transparent;
    box-shadow: none;
    color: var(--ink-2);
  }

  .place:hover {
    background: var(--chrome-hover);
    color: var(--ink);
  }

  .place.active {
    background: var(--surface);
    border-color: var(--line);
    box-shadow: var(--shadow-raise);
    color: var(--ink);
  }

  .place.active :global(.icon) {
    color: var(--accent);
  }

  .section {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 10px 8px 4px 16px;
    border-top: 1px solid var(--line);
    font-size: var(--fs-sm);
    font-weight: 600;
    color: var(--ink-2);
  }

  .search {
    flex-direction: row;
    align-items: center;
    gap: 6px;
    margin: 4px 10px 6px;
    padding: 0 8px;
    height: 28px;
    border-radius: var(--r-sm);
    background: oklch(0.935 0.005 95);
    color: var(--ink-3);
  }

  .search:focus-within {
    background: var(--surface);
    box-shadow: 0 0 0 1px var(--accent);
  }

  .search input {
    flex: 1;
    min-width: 0;
    height: 26px;
    padding: 0;
    border: none;
    background: transparent;
    box-shadow: none;
    font-size: var(--fs-base);
  }

  kbd {
    font-family: var(--font-ui);
    font-size: 10px;
    color: var(--ink-3);
    padding: 0 4px;
    border: 1px solid var(--line-strong);
    border-radius: 4px;
    line-height: 15px;
  }

  .search:focus-within kbd {
    display: none;
  }

  .list {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 2px 8px 12px;
  }

  ul {
    list-style: none;
    margin: 0;
    padding: 0;
  }

  li {
    display: flex;
    align-items: center;
    border-radius: var(--r-sm);
  }

  li:hover {
    background: var(--chrome-hover);
  }

  li.current {
    background: var(--accent-soft);
  }

  li.current .title {
    color: var(--ink);
    font-weight: 500;
  }

  li.dim .title {
    color: var(--ink-3);
  }

  .task {
    flex: 1;
    min-width: 0;
    justify-content: flex-start;
    gap: 9px;
    height: 30px;
    padding: 0 8px;
    border: none;
    background: transparent;
    box-shadow: none;
    font-weight: 400;
  }

  .title {
    flex: 1;
    min-width: 0;
    text-align: left;
    overflow: hidden;
    text-overflow: ellipsis;
    color: var(--ink-2);
  }

  .id {
    font-size: var(--fs-xs);
    color: var(--ink-3);
  }

  .live {
    position: relative;
    width: 26px;
    height: 26px;
    padding: 0;
    margin-right: 2px;
    border: none;
    background: transparent;
    box-shadow: none;
    color: var(--accent);
  }

  .live:hover {
    background: var(--surface);
  }

  .pulse {
    position: absolute;
    right: 3px;
    bottom: 4px;
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--accent);
    border: 1px solid var(--chrome);
  }

  .group {
    width: 100%;
    justify-content: flex-start;
    gap: 6px;
    height: 28px;
    margin-top: 8px;
    padding: 0 8px;
    border: none;
    background: transparent;
    box-shadow: none;
    color: var(--ink-3);
    font-size: var(--fs-sm);
  }

  .group:hover {
    background: var(--chrome-hover);
    color: var(--ink-2);
  }

  .count {
    margin-left: auto;
    font-weight: 400;
  }

  .note {
    padding: 8px;
    color: var(--ink-3);
    font-size: var(--fs-sm);
  }

  footer {
    border-top: 1px solid var(--line);
    padding: 8px;
  }

  .disconnect {
    width: 100%;
    justify-content: flex-start;
    gap: 10px;
    padding: 0 8px;
  }
</style>
