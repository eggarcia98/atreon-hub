<script lang="ts" module>
  /** Counts Chrome installs, so that every card reads its state again. */
  const installs = $state({ count: 0 });
</script>

<script lang="ts">
  // The device simulator or the room browser on the Integrations page:
  // install Chrome, switch the feature on or off, and see which rooms use it.
  import { untrack } from 'svelte';
  import { api, errorMessage, type DeviceSimulator } from './api';
  import { ask } from './confirm.svelte';
  import { browser, simulator, type LinkKind } from './devices.svelte';
  import Icon from './Icon.svelte';
  import InstallModal from './InstallModal.svelte';
  import { openRoom } from './router.svelte';
  import Switch from './Switch.svelte';

  let { kind }: { kind: LinkKind } = $props();

  const rooms = $derived(kind === 'browser');
  const title = $derived(rooms ? 'Room browser' : 'Device simulator');

  let status = $state<DeviceSimulator | null>(null);
  let installing = $state(false);
  let busy = $state(false);
  let error = $state('');

  function apply(next: DeviceSimulator | undefined) {
    status = next ?? null;
    (rooms ? browser : simulator).enabled = next?.enabled ?? false;
  }

  async function load() {
    try {
      const integrations = await api.integrations();
      apply(rooms ? integrations.room_browser : integrations.device_simulator);
    } catch (e) {
      error = errorMessage(e);
    }
  }

  async function toggle(enabled: boolean) {
    busy = true;
    error = '';
    try {
      // Rooms may have opened devices since the page was loaded.
      if (!enabled) await load();
      const open = status?.rooms.reduce((n, r) => n + r.devices, 0) ?? 0;
      if (
        !enabled &&
        open > 0 &&
        !(await ask(
          rooms
            ? `Turn the room browser off? This closes ${open === 1 ? 'the open browser' : `all ${open} open browsers`} and signs out of everything in them.`
            : `Turn the device simulator off? This closes ${open === 1 ? 'the open device' : `all ${open} open devices`} and signs out of everything on them.`,
          { confirmLabel: 'Turn off', danger: true },
        ))
      )
        return;
      apply(await (rooms ? api.setRoomBrowser(enabled) : api.setDeviceSimulator(enabled)));
    } catch (e) {
      error = errorMessage(e);
    } finally {
      busy = false;
    }
  }

  function installed() {
    installing = false;
    installs.count++;
  }

  $effect(() => {
    void installs.count;
    untrack(load);
  });
</script>

{#if status || error}
  <div class="panel">
    <div class="panel-head">
      <h2>{title}</h2>
      {#if status}
        {#if !status.supported}
          <span class="badge">Not supported</span>
        {:else if !status.installed}
          <span class="badge">Chrome not installed</span>
        {:else if status.enabled}
          <span class="badge ok"><Icon name="check" size={12} />On</span>
        {:else}
          <span class="badge">Off</span>
        {/if}
      {/if}
    </div>
    <div class="panel-body">
      <p class="hint">
        {#if rooms}
          Browse from a room with a desktop browser. It runs in Chrome on this server; the room's Browser tab
          shows it and sends it your mouse and keyboard.
        {:else}
          Test web apps on a simulated iPhone or Pixel. The phone runs in Chrome on this server; a session shows
          its screen and sends it your taps and typing.
        {/if}
      </p>
      {#if error}<p class="error" role="alert">{error}</p>{/if}

      {#if !status}
        <button onclick={() => { error = ''; void load(); }}>Retry</button>
      {:else if !status.supported}
        <p>{status.unsupported_reason ?? `This server cannot run the ${title.toLowerCase()}.`}</p>
      {:else if !status.installed}
        <button class="primary" onclick={() => (installing = true)}><Icon name="download" size={14} />Install Chrome</button>
      {:else}
        <dl>
          <dt>{rooms ? 'Browser' : 'Simulator'}</dt>
          <dd>
            <Switch checked={status.enabled} label={title} {busy} onchange={toggle} />
            {status.enabled ? 'On' : 'Off'}
          </dd>
          <dt>Chrome</dt>
          <dd class="mono">{status.version ?? 'Installed'}</dd>
          <dt>Limit</dt>
          <dd>{rooms ? `${status.limit} rooms at once` : `${status.limit} devices at once, across all rooms`}</dd>
          <dt>In use</dt>
          <dd class="rooms">
            {#each status.rooms as room (room.id)}
              <span><button class="link" onclick={() => openRoom(room.id)}>{room.name}</button>{rooms ? '' : ` (${room.devices})`}</span>
            {:else}
              None
            {/each}
          </dd>
        </dl>
      {/if}
    </div>
  </div>
{/if}

{#if installing}
  <InstallModal tool="google-chrome" feature={title.toLowerCase()} onclose={installed} />
{/if}

<style>
  .hint {
    color: var(--ink-3);
    font-size: var(--fs-sm);
    margin-bottom: 12px;
  }

  dl {
    display: grid;
    grid-template-columns: max-content 1fr;
    align-items: center;
    gap: 8px 16px;
    margin: 0;
  }

  dt {
    color: var(--ink-3);
  }

  dd {
    margin: 0;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 10px;
    min-width: 0;
    overflow-wrap: anywhere;
  }

  .link {
    white-space: normal;
  }

  .badge.ok {
    display: inline-flex;
    align-items: center;
    gap: 4px;
  }

  :global(html.phone) {
    dl {
      grid-template-columns: minmax(0, 1fr);
      gap: 2px;
    }

    dd + dt {
      margin-top: 8px;
    }

    /* A switch keeps its shape: the shared 44px button height would round it. */
    dd :global(button.switch:not(.link)) {
      min-height: 0;
    }
  }
</style>
