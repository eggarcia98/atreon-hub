<script lang="ts">
  import { onMount, untrack } from 'svelte';
  import { ApiError, api, clearToken, errorMessage, getToken, type Instance } from './lib/api';
  import { data, startPolling } from './lib/data.svelte';
  import ConfirmDialog from './lib/ConfirmDialog.svelte';
  import NewRoomModal from './lib/NewRoomModal.svelte';
  import { ui } from './lib/router.svelte';
  import SessionTabs from './lib/SessionTabs.svelte';
  import Sidebar from './lib/Sidebar.svelte';
  import RoomInspector from './lib/RoomInspector.svelte';
  import Agents from './routes/Agents.svelte';
  import Home from './routes/Home.svelte';
  import Integrations from './routes/Integrations.svelte';
  import Login from './routes/Login.svelte';
  import Repositories from './routes/Repositories.svelte';
  import RunView from './routes/RunView.svelte';

  let instance = $state<Instance | null>(null);
  let checking = $state(true);
  let error = $state('');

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

  // Sessions waiting for review are counted in the browser tab's title,
  // so they show from other windows too.
  const reviews = $derived(Object.values(data.activity).filter((a) => a === 'waiting').length);

  function disconnect() {
    clearToken();
    instance = null;
  }

  // Poll while connected. Untracked: the poll reads the data it refreshes,
  // which must not restart it.
  $effect(() => {
    if (!instance) return;
    return untrack(() => startPolling(() => ui.tabs));
  });

  onMount(() => {
    if (getToken()) verify();
    else checking = false;
  });
</script>

<svelte:head>
  <title>{instance ? `${reviews ? `(${reviews}) ` : ''}Atreon · ${instance.name}` : 'Atreon Hub'}</title>
</svelte:head>

{#if checking}
  <div class="connecting" aria-live="polite">Connecting…</div>
{:else if !instance}
  <Login onconnected={(i) => (instance = i)} initialError={error} />
{:else}
  <div class="app">
    <Sidebar {instance} ondisconnect={disconnect} />
    <section class="workspace">
      <SessionTabs />
      <main>
        {#if ui.view.kind === 'session'}
          {#key ui.view.run}
            <RunView id={ui.view.run} />
          {/key}
        {:else if ui.view.kind === 'repositories'}
          <Repositories />
        {:else if ui.view.kind === 'agents'}
          <Agents />
        {:else if ui.view.kind === 'integrations'}
          <Integrations />
        {:else if ui.view.kind === 'files'}
          <!-- Loaded on first use: the editor is the largest part of the UI. -->
          {#await import('./routes/Files.svelte')}
            <p class="lazy"><span class="spinner"></span>Loading the file explorer…</p>
          {:then { default: Files }}
            <Files />
          {:catch e}
            <div class="lazy">
              <p class="error">Could not load the file explorer: {e instanceof Error ? e.message : e}</p>
              <p class="muted">The server may have been updated since this page was opened.</p>
              <button onclick={() => location.reload()}>Reload the page</button>
            </div>
          {/await}
        {:else}
          <Home {instance} />
        {/if}
      </main>
    </section>
  </div>

  {#if ui.newRoom}
    <NewRoomModal onclose={() => (ui.newRoom = false)} />
  {/if}
  {#if ui.inspect !== null}
    {#key ui.inspect}
      <RoomInspector id={ui.inspect} onclose={() => (ui.inspect = null)} />
    {/key}
  {/if}
{/if}
<ConfirmDialog />

<style>
  .lazy {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 8px;
    padding: 24px;
    color: var(--ink-3);
  }

  p.lazy {
    flex-direction: row;
    align-items: center;
  }

  .app {
    display: grid;
    grid-template-columns: 252px minmax(0, 1fr);
    height: 100vh;
  }

  .workspace {
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
    background: var(--canvas);
  }

  main {
    flex: 1;
    min-height: 0;
    overflow: auto;
  }

  .connecting {
    height: 100vh;
    display: grid;
    place-items: center;
    color: var(--ink-3);
    background: var(--chrome);
  }
</style>
