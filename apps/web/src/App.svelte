<script lang="ts">
  import { onMount } from 'svelte';
  import { ApiError, api, clearToken, errorMessage, getToken, type Instance } from './lib/api';
  import { route } from './lib/router.svelte';
  import Agents from './routes/Agents.svelte';
  import Login from './routes/Login.svelte';
  import Repositories from './routes/Repositories.svelte';
  import RunView from './routes/RunView.svelte';
  import TaskSidebar from './lib/TaskSidebar.svelte';
  import TaskDetail from './routes/TaskDetail.svelte';
  import Tasks from './routes/Tasks.svelte';

  let instance = $state<Instance | null>(null);
  let checking = $state(true);
  let error = $state('');

  const parts = $derived(route.path.split('/').filter(Boolean));

  async function verify() {
    checking = true;
    error = '';
    try {
      instance = await api.instance();
    } catch (e) {
      instance = null;
      if (e instanceof ApiError && e.status === 401) clearToken();
      else error = errorMessage(e);
    } finally {
      checking = false;
    }
  }

  // The task list beside every page; hidden by default on narrow screens.
  // Remembered in this browser only.
  const SIDEBAR_KEY = 'atreon.sidebar';
  function readSidebar(): boolean {
    try {
      const saved = localStorage.getItem(SIDEBAR_KEY);
      if (saved) return saved === 'shown';
    } catch {
      // Storage unavailable.
    }
    return window.innerWidth >= 900;
  }
  let sidebar = $state(readSidebar());
  function toggleSidebar() {
    sidebar = !sidebar;
    try {
      localStorage.setItem(SIDEBAR_KEY, sidebar ? 'shown' : 'hidden');
    } catch {
      // The choice lasts until reload.
    }
  }

  function signOut() {
    clearToken();
    instance = null;
  }

  onMount(() => {
    if (getToken()) verify();
    else checking = false;
  });
</script>

{#if checking}
  <p class="center muted">Connecting…</p>
{:else if !instance}
  <Login onconnected={(i) => (instance = i)} initialError={error} />
{:else}
  <header>
    <button
      class="toggle"
      onclick={toggleSidebar}
      aria-pressed={sidebar}
      title={sidebar ? 'Hide the task list' : 'Show the task list'}>☰</button
    >
    <div class="brand">
      Atreon Hub
      <span class="instance" title="Instance {instance.id}">{instance.name}</span>
    </div>
    <nav>
      <a href="#/tasks" class:active={parts[0] !== 'repositories' && parts[0] !== 'agents'}>Tasks</a>
      <a href="#/repositories" class:active={parts[0] === 'repositories'}>Repositories</a>
      <a href="#/agents" class:active={parts[0] === 'agents'}>Agents</a>
    </nav>
    <button onclick={signOut}>Disconnect</button>
  </header>
  <div class="layout">
  {#if sidebar}<TaskSidebar />{/if}
  <main class:wide={parts[0] === 'runs'}>
    {#if parts[0] === 'repositories'}
      <Repositories />
    {:else if parts[0] === 'agents'}
      <Agents />
    {:else if parts[0] === 'tasks' && parts[1]}
      {#key parts[1]}
        <TaskDetail id={Number(parts[1])} />
      {/key}
    {:else if parts[0] === 'runs' && parts[1]}
      {#key parts[1]}
        <RunView id={parts[1]} />
      {/key}
    {:else}
      <Tasks />
    {/if}
  </main>
  </div>
{/if}

<style>
  header {
    display: flex;
    align-items: center;
    gap: 24px;
    padding: 10px 20px;
    border-bottom: 1px solid var(--border);
    background: var(--surface);
  }

  .brand {
    font-weight: 600;
    display: flex;
    align-items: center;
    gap: 10px;
  }

  .instance {
    font-size: 12px;
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.04em;
    padding: 2px 8px;
    border-radius: 4px;
    background: var(--accent);
    color: var(--accent-text);
  }

  nav {
    display: flex;
    gap: 16px;
    flex: 1;
  }

  nav a {
    color: var(--muted);
  }

  nav a.active {
    color: var(--text);
    font-weight: 600;
  }

  header {
    height: 49px;
  }

  .toggle {
    padding: 2px 8px;
    font-size: 16px;
    line-height: 1.2;
  }

  .layout {
    display: flex;
    align-items: flex-start;
  }

  main {
    flex: 1;
    min-width: 0;
    max-width: 1200px;
    margin: 0 auto;
    padding: 20px;
  }

  main.wide {
    max-width: none;
    padding: 12px 16px;
  }

  .center {
    text-align: center;
    margin-top: 20vh;
  }
</style>
