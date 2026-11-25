<script lang="ts">
  import { onMount } from 'svelte';
  import { ApiError, api, clearToken, errorMessage, getToken, type Instance } from './lib/api';
  import { route } from './lib/router.svelte';
  import Login from './routes/Login.svelte';
  import Repositories from './routes/Repositories.svelte';
  import RunView from './routes/RunView.svelte';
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
    <div class="brand">
      AI Session Manager
      <span class="instance" title="Instance {instance.id}">{instance.name}</span>
    </div>
    <nav>
      <a href="#/tasks" class:active={parts[0] !== 'repositories'}>Tasks</a>
      <a href="#/repositories" class:active={parts[0] === 'repositories'}>Repositories</a>
    </nav>
    <button onclick={signOut}>Disconnect</button>
  </header>
  <main>
    {#if parts[0] === 'repositories'}
      <Repositories />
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

  main {
    max-width: 1200px;
    margin: 0 auto;
    padding: 20px;
  }

  .center {
    text-align: center;
    margin-top: 20vh;
  }
</style>
