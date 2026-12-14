<script lang="ts">
  import { onMount, untrack } from 'svelte';
  import { ApiError, api, clearToken, errorMessage, getToken, type Instance } from './lib/api';
  import { data, reconnectingTerminals, startPolling } from './lib/data.svelte';
  import ConfirmDialog from './lib/ConfirmDialog.svelte';
  import NewRoomModal from './lib/NewRoomModal.svelte';
  import ProposalPopup from './lib/ProposalPopup.svelte';
  import { layout } from './lib/layout.svelte';
  import { closeNewRoom, closeRoom, ui } from './lib/router.svelte';
  import Sidebar from './lib/Sidebar.svelte';
  import RoomInspector from './lib/RoomInspector.svelte';
  import TopBar from './lib/TopBar.svelte';
  import Agents from './routes/Agents.svelte';
  import Home from './routes/Home.svelte';
  import Integrations from './routes/Integrations.svelte';
  import Login from './routes/Login.svelte';
  import Repositories from './routes/Repositories.svelte';
  import RunView from './routes/RunView.svelte';
  import Settings from './routes/Settings.svelte';
  import Updates from './routes/Updates.svelte';
  import { loadSettings } from './lib/settings.svelte';
  import { reloadNow, startUpdateChecks, update } from './lib/update.svelte';

  let instance = $state<Instance | null>(null);
  let checking = $state(true);
  let error = $state('');
  const reconnectMessage = 'Lost connection to the server. Reconnecting…';
  const reconnecting = $derived(!!instance && (data.reconnecting || reconnectingTerminals.size > 0));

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
    untrack(loadSettings);
    return untrack(() => startPolling(() => ui.tabs));
  });

  // Phone layout: the sidebar is a drawer over the workspace. While it is
  // open, the workspace takes no focus or taps; while it is closed, the
  // drawer is off screen and takes none either.
  const drawerOpen = $derived(layout.phone && ui.drawer);
  let nav = $state<HTMLElement>();
  $effect(() => {
    if (drawerOpen) nav?.focus();
  });

  function onkey(event: KeyboardEvent) {
    if (event.key === 'Escape' && drawerOpen) ui.drawer = false;
  }

  onMount(() => {
    if (getToken()) verify();
    else checking = false;
    return startUpdateChecks();
  });
</script>

<svelte:head>
  <title>{instance ? `${reviews ? `(${reviews}) ` : ''}Atreon · ${instance.name}` : 'Atreon Hub'}</title>
</svelte:head>

<svelte:window onkeydown={onkey} />

<div class="connection-status" role="status">
  {#if reconnecting}{reconnectMessage}{/if}
</div>
<div class="connection-notch" class:reconnecting aria-hidden="true">{reconnectMessage}</div>

{#if checking}
  <div class="connecting" aria-live="polite">Connecting…</div>
{:else if !instance}
  <Login onconnected={(i) => (instance = i)} initialError={error} />
{:else}
  <div class="app">
    <div
      class="nav"
      class:open={drawerOpen}
      bind:this={nav}
      tabindex="-1"
      inert={layout.phone && !ui.drawer}
    >
      <Sidebar {instance} ondisconnect={disconnect} />
    </div>
    {#if drawerOpen}
      <div class="scrim" role="presentation" onclick={() => (ui.drawer = false)}></div>
    {/if}
    <section class="workspace" inert={drawerOpen}>
      {#if layout.phone}<TopBar />{/if}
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
        {:else if ui.view.kind === 'updates'}
          <Updates />
        {:else if ui.view.kind === 'settings'}
          <Settings {instance} />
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

  <ProposalPopup />
  {#if ui.newRoom}
    <NewRoomModal onclose={closeNewRoom} pre={ui.newPreRoom} prefill={ui.roomPrefill} />
  {/if}
  {#if ui.inspect !== null}
    {#key ui.inspect}
      <RoomInspector id={ui.inspect} onclose={closeRoom} />
    {/key}
  {/if}
{/if}
{#if update.available}
  <div class="updated" role="status">
    Atreon was updated. Save your edits, then reload to use the new version.
    <button class="small primary" onclick={reloadNow}>Reload</button>
  </div>
{/if}
<ConfirmDialog />

<style>
  .connection-status {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip-path: inset(50%);
  }

  .connection-notch {
    position: fixed;
    inset-block-start: 0;
    inset-inline-start: 50%;
    z-index: 60;
    padding: calc(8px + env(safe-area-inset-top)) 30px 10px;
    border-radius: 0 0 20px 20px;
    background: var(--danger);
    box-shadow: 0 4px 10px color-mix(in oklch, var(--danger) 18%, transparent);
    color: #fff;
    font-size: var(--fs-sm);
    font-weight: 600;
    inline-size: max-content;
    max-inline-size: calc(100% - 24px);
    text-align: center;
    pointer-events: none;
    visibility: hidden;
    transform: translate(-50%, -100%);
    transition: transform 220ms ease-in-out, visibility 220ms;
  }

  .connection-notch.reconnecting {
    visibility: visible;
    transform: translate(-50%, 0);
  }

  @media (prefers-reduced-motion: reduce) {
    .connection-notch {
      transition: none;
    }
  }

  .updated {
    position: fixed;
    left: 50%;
    bottom: calc(16px + env(safe-area-inset-bottom));
    z-index: 50;
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 8px 8px 8px 14px;
    border: 1px solid var(--line);
    border-radius: var(--r-md);
    background: var(--surface);
    box-shadow: var(--shadow-raise);
    color: var(--ink);
    font-size: var(--fs-sm);
    transform: translateX(-50%);
  }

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
    height: 100dvh;
  }

  /* On the desktop the sidebar is the grid's first column. */
  .nav {
    display: contents;
  }

  .nav:focus {
    outline: none;
  }

  :global(html.phone) {
    .connection-notch {
      inset-block-start: var(--viewport-top, 0px);
    }

    .app {
      grid-template-columns: minmax(0, 1fr);
    }

    /* The sidebar slides in from the left, over the workspace. */
    .nav {
      position: fixed;
      inset: 0 auto 0 0;
      z-index: 30;
      display: flex;
      flex-direction: column;
      width: min(320px, 86vw);
      padding: env(safe-area-inset-top) 0 env(safe-area-inset-bottom) env(safe-area-inset-left);
      background: var(--chrome);
      box-shadow: var(--shadow-modal);
      transform: translateX(-100%);
      visibility: hidden;
      transition:
        transform 260ms var(--ease-out),
        visibility 0s 260ms;
    }

    .nav.open {
      transform: none;
      visibility: visible;
      transition: transform 260ms var(--ease-out);
    }

    .nav > :global(aside) {
      flex: 1;
      border-right: none;
    }

    .scrim {
      position: fixed;
      inset: 0;
      z-index: 29;
      background: oklch(0.24 0.012 255 / 26%);
      animation: fade-in 160ms var(--ease-out);
    }

    main {
      padding-bottom: env(safe-area-inset-bottom);
    }

    .updated {
      right: 8px;
      left: 8px;
      transform: none;
    }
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
    height: 100dvh;
    display: grid;
    place-items: center;
    color: var(--ink-3);
    background: var(--chrome);
  }
</style>
