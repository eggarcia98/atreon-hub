<script lang="ts">
  // The phone layout's top bar, in place of the sidebar: the menu button
  // opens the sidebar as a drawer; in a session, a Back button returns to
  // where the session was opened from. Desktop never shows it.
  import { AGENT_LABELS } from './api';
  import { data, ensureRun, roomById, roomOfRun } from './data.svelte';
  import Icon from './Icon.svelte';
  import { back, openRoom, PLACES, ui } from './router.svelte';

  /** Sessions finished and not looked at since: the menu button shows a dot. */
  const reviews = $derived(Object.values(data.activity).filter((a) => a === 'waiting').length);

  const session = $derived(ui.view.kind === 'session' ? ui.view.run : null);
  const room = $derived(session ? roomById(roomOfRun(session)) : undefined);
  const agent = $derived(session ? AGENT_LABELS[ensureRun(session)?.tool ?? ''] : undefined);
  const place = $derived(PLACES.find((p) => p.kind === ui.view.kind));
</script>

<header class="topbar">
  {#if session}
    <button class="bar-button" aria-label="Back" onclick={back}>
      <Icon name="arrow-left" size={18} />
    </button>
  {:else}
    <button
      class="bar-button"
      aria-label={reviews ? `Menu, ${reviews} ${reviews === 1 ? 'session' : 'sessions'} to review` : 'Menu'}
      aria-expanded={ui.drawer}
      onclick={() => (ui.drawer = true)}
    >
      <Icon name="menu" size={18} />
      {#if reviews}<span class="dot" aria-hidden="true"></span>{/if}
    </button>
  {/if}

  <div class="heading">
    {#if session}
      <h1>{room?.title ?? 'Session'}</h1>
      <span class="meta">{room ? `#${room.id} · ` : ''}{agent ?? 'Console'}</span>
    {:else}
      <h1>{place?.label ?? (ui.view.kind === 'settings' ? 'Settings' : 'Atreon')}</h1>
    {/if}
  </div>

  {#if room}
    <button class="bar-button" aria-label="Room details" onclick={() => openRoom(room.id)}>
      <Icon name="settings" size={18} />
    </button>
  {/if}
</header>

<style>
  .topbar {
    display: flex;
    align-items: center;
    gap: 4px;
    flex: none;
    min-height: calc(52px + env(safe-area-inset-top));
    padding: env(safe-area-inset-top) max(6px, env(safe-area-inset-right)) 0 max(6px, env(safe-area-inset-left));
    border-bottom: 1px solid var(--line);
    background: var(--chrome);
  }

  .bar-button {
    position: relative;
    flex: none;
    width: 44px;
    height: 44px;
    padding: 0;
    border: none;
    border-radius: var(--r-md);
    background: transparent;
    box-shadow: none;
    color: var(--ink-2);
  }

  .bar-button:active {
    background: var(--chrome-hover);
  }

  /* Waiting for review: the warning colour the sidebar uses for it. */
  .dot {
    position: absolute;
    top: 10px;
    right: 9px;
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--warn-dot);
    box-shadow: 0 0 0 2px var(--chrome);
  }

  .heading {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    padding-left: 4px;
    line-height: 1.25;
  }

  h1 {
    font-size: var(--fs-lg);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .meta {
    color: var(--ink-3);
    font-size: var(--fs-sm);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
</style>
