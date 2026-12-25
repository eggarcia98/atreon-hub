<script lang="ts">
  // A room's simulated devices: in the session's side panel on the desktop,
  // and over the whole screen on a phone, where the controls are a sheet
  // behind two floating buttons.
  import { onMount } from 'svelte';
  import DeviceDialog from './DeviceDialog.svelte';
  import DeviceScreen from './DeviceScreen.svelte';
  import { hexColor, cssColor, webAddress } from './deviceFrame';
  import { DeviceLink } from './devices.svelte';
  import Icon from './Icon.svelte';
  import { openRoom } from './router.svelte';

  let { room, phone = false, onleave }: { room: number; phone?: boolean; onleave?: () => void } = $props();

  // One view per room: the parent keys it by room.
  // svelte-ignore state_referenced_locally
  const link = new DeviceLink(room);

  const snapshot = $derived(link.state);
  const device = $derived(link.device);
  const devices = $derived(snapshot?.devices ?? []);
  const others = $derived(snapshot?.others ?? []);
  const free = $derived(!!snapshot && snapshot.in_use < snapshot.limit);
  const name = (profile: string) => (profile === 'screen' ? (phone ? 'This screen' : 'On the phone') : (snapshot?.profiles[profile]?.name ?? profile));

  let screen = $state<DeviceScreen>();
  let address = $state('');
  let editing = $state(false);
  let picked = $state<'iphone' | 'pixel'>('iphone');

  $effect(() => {
    const url = device?.url ?? '';
    if (!editing) address = url === 'about:blank' ? '' : url;
  });

  function submit(e: SubmitEvent) {
    e.preventDefault();
    link.error = '';
    (document.activeElement as HTMLElement | null)?.blur();
    if (device) link.send({ t: 'go', url: address.trim() });
    else if (free) link.openDevice(picked, address.trim());
    else return;
    sheet(false);
  }

  function act(t: 'back' | 'reload' | 'close' | 'clear') {
    link.error = '';
    link.send({ t });
    if (t === 'clear') sheet(false);
  }

  function pickProfile(e: Event) {
    const value = (e.currentTarget as HTMLSelectElement).value as 'iphone' | 'pixel' | 'screen';
    if (device) screen?.setProfile(value, device.standalone);
    else if (value !== 'screen') picked = value;
  }

  function second() {
    if (!device) return;
    // The other phone model; a device with a lent size does not say which it was.
    link.openDevice(devices.some((d) => d.profile === 'pixel') ? 'iphone' : 'pixel', webAddress(device.url));
  }

  // ----- phone ----------------------------------------------------------------

  let open = $state(false);
  let leaveButton = $state<HTMLButtonElement>();
  let menuButton = $state<HTMLButtonElement>();
  let keyboardOpen = $state(false);

  function sheet(on: boolean) {
    if (!phone || on === open) return;
    open = on;
    if (on) {
      screen?.closeKeyboard();
      // After it is visible again, so that it can take focus.
      requestAnimationFrame(() => leaveButton?.focus());
    } else {
      menuButton?.focus({ preventScroll: true });
    }
  }

  // Without a device there is nothing to see but the controls.
  let offered = false;
  $effect(() => {
    if (phone && snapshot && !device && !offered) {
      offered = true;
      sheet(true);
    }
    if (device) offered = false;
  });

  const canFullScreen = !!document.documentElement.requestFullscreen;

  function fullScreen() {
    sheet(false);
    void document.documentElement.requestFullscreen({ navigationUI: 'hide' }).catch(() => {});
  }

  // iPhone colours the area around the clock from the page behind the app:
  // it follows the device's colour, and is put back on leaving.
  const meta = document.querySelector<HTMLMetaElement>('meta[name="theme-color"]');
  const before = {
    root: document.documentElement.style.background,
    body: document.body.style.background,
    theme: meta?.content ?? '',
  };

  function tint(color: [number, number, number] | null) {
    document.documentElement.style.background = color ? cssColor(color) : before.root;
    document.body.style.background = color ? cssColor(color) : before.body;
    if (meta) meta.content = color ? hexColor(color) : before.theme;
  }

  $effect(() => {
    if (phone) tint(device?.color ?? null);
  });

  // The two floating buttons can be dragged away from what they cover, and
  // stay above the on-screen keyboard.
  let viewport = $state({ top: 0, height: window.innerHeight });
  let fabs = $state<HTMLDivElement>();
  let fabAt = $state<{ top: number; right: boolean; x: number | null }>({ top: window.innerHeight / 2, right: true, x: null });
  const fabTop = $derived(Math.max(0, Math.min(fabAt.top, viewport.height - (fabs?.offsetHeight ?? 96) - 8)));
  let drag = { x: 0, y: 0, held: false, moved: false, wasOpen: false };

  function fabDown(e: PointerEvent) {
    e.preventDefault();
    drag = { x: e.clientX, y: e.clientY, held: true, moved: false, wasOpen: keyboardOpen };
  }

  function fabMove(e: PointerEvent) {
    if (!drag.held || (!drag.moved && Math.hypot(e.clientX - drag.x, e.clientY - drag.y) < 8)) return;
    if (!drag.moved) {
      drag.moved = true;
      fabs?.setPointerCapture(e.pointerId);
    }
    fabAt = {
      top: Math.max(0, e.clientY - (fabs?.offsetHeight ?? 96) / 2),
      right: false,
      x: Math.min(window.innerWidth - 44, Math.max(0, e.clientX - 22)),
    };
  }

  function fabUp() {
    drag.held = false;
    if (drag.moved) fabAt = { ...fabAt, right: (fabAt.x ?? 0) + 22 > window.innerWidth / 2, x: null };
  }

  function fabKeyboard(e: MouseEvent) {
    // A drag ends in a click too; a click from the keyboard has no detail.
    if (e.detail && drag.moved) return;
    screen?.toggleKeyboard(!(e.detail ? drag.wasOpen : keyboardOpen));
  }

  function fabMenu(e: MouseEvent) {
    if (e.detail && drag.moved) return;
    sheet(true);
  }

  function escape(e: KeyboardEvent) {
    if (e.key !== 'Escape' || !open || link.dialog) return;
    e.preventDefault();
    sheet(false);
  }

  let root: HTMLDivElement;

  onMount(() => {
    link.open();
    const visual = window.visualViewport;
    const track = () => {
      viewport = { top: visual?.offsetTop ?? 0, height: visual?.height ?? window.innerHeight };
    };
    if (phone) {
      track();
      visual?.addEventListener('resize', track);
      visual?.addEventListener('scroll', track);
      root.focus({ preventScroll: true });
    }
    return () => {
      visual?.removeEventListener('resize', track);
      visual?.removeEventListener('scroll', track);
      link.destroy();
      if (phone) tint(null);
    };
  });
</script>

<svelte:window onkeydown={escape} />

{#snippet rooms()}
  {#each others as other, i (other.id)}{i ? ', ' : ''}<button class="link" onclick={() => openRoom(other.id)}>{other.name}</button>{/each}
{/snippet}

{#snippet empty()}
  {#if !snapshot}
    <p>{link.connected ? '' : 'Connecting…'}</p>
  {:else if !snapshot.installed}
    <p>Chrome is not installed. Install it in Integrations.</p>
  {:else if free}
    <p>Enter an address to start a device.</p>
  {:else if others.length}
    <p>All {snapshot.limit} devices are in use by {@render rooms()}. Close one there first.</p>
  {:else}
    <p>All {snapshot.limit} devices are in use. Close one first.</p>
  {/if}
{/snippet}

<div
  class="devices"
  class:phone
  bind:this={root}
  role={phone ? 'dialog' : undefined}
  aria-modal={phone ? 'true' : undefined}
  aria-label={phone ? 'Device' : undefined}
  tabindex="-1"
  style={phone ? `top:${viewport.top}px;height:${viewport.height}px;${device?.color ? `--device-page:${cssColor(device.color)}` : ''}` : undefined}
>
  {#if phone && open}
    <div class="shade" role="presentation" onclick={() => sheet(false)}></div>
  {/if}
  <div class="controls" class:open role={phone ? 'group' : undefined} aria-label="Device controls">
    {#if phone}
      <button class="primary leave" bind:this={leaveButton} onclick={onleave}>Back to session</button>
    {/if}
    <form class="bar" onsubmit={submit}>
      <button type="button" class="icon" title="Back" aria-label="Back" disabled={!device} onclick={() => act('back')}>
        <Icon name="arrow-left" size={14} />
      </button>
      <button type="button" class="icon" title="Reload" aria-label="Reload" disabled={!device} onclick={() => act('reload')}>
        <Icon name="refresh" size={14} />
      </button>
      <input
        class="address"
        bind:value={address}
        aria-label="Address"
        placeholder="localhost:3000"
        autocapitalize="off"
        autocomplete="off"
        autocorrect="off"
        spellcheck="false"
        enterkeyhint="go"
        onfocus={() => (editing = true)}
        onblur={() => (editing = false)}
      />
      <select class="picker" aria-label="Device" value={device?.profile ?? picked} onchange={pickProfile}>
        <option value="iphone">{name('iphone')}</option>
        <option value="pixel">{name('pixel')}</option>
        {#if device && (phone || device.profile === 'screen')}
          <!-- Only a phone can lend its own size. -->
          <option value="screen" disabled={!phone}>{name('screen')}</option>
        {/if}
      </select>
      {#if !phone}
        <button type="button" class="icon" title="Keyboard" aria-label="Keyboard" disabled={!device} onclick={() => screen?.focusScreen()}>
          <Icon name="keyboard" size={14} />
        </button>
      {/if}
    </form>
    <div class="options">
      <label class="check">
        <input
          type="checkbox"
          checked={device?.standalone ?? false}
          disabled={!device || (!phone && device.profile === 'screen')}
          onchange={(e) => device && screen?.setProfile(device.profile, e.currentTarget.checked)}
        />PWA mode
      </label>
      <button
        class="small"
        title="Clears cached files and offline storage, then reloads. Sign-ins are kept."
        disabled={!device}
        onclick={() => act('clear')}
      >
        {link.cleared ? 'Cache cleared' : 'Clear cache'}
      </button>
      {#if phone && canFullScreen}
        <button class="small" onclick={fullScreen}>Full screen</button>
      {/if}
      <button class="ghost small" disabled={!device} onclick={() => act('close')}>
        <Icon name="x" size={14} />Close device
      </button>
    </div>
    {#if devices.length}
      <div class="chips" role="group" aria-label="Open devices">
        {#each devices as d (d.id)}
          <button class="small" class:on={d.id === link.current} aria-pressed={d.id === link.current} onclick={() => link.show(d.id)}>
            {d.id + 1} · {name(d.profile)}
          </button>
        {/each}
        {#if devices.length < (snapshot?.limit ?? 0) && free}
          <button class="small" onclick={second}>+ Second device</button>
        {/if}
      </div>
      {#if !free && others.length}
        <p class="note muted small">No second device: in use by {@render rooms()}.</p>
      {/if}
    {/if}
    {#if phone && !device && snapshot && !free}
      <div class="note muted small">{@render empty()}</div>
    {/if}
  </div>
  <div class="status" role="status">
    {#if link.cleared}<span class="visually-hidden">Cache cleared</span>{/if}
    {#if snapshot && !link.connected}<p class="warn-text">Disconnected. Retrying…</p>{/if}
  </div>
  {#if link.error}<p class="error" role="alert">{link.error}</p>{/if}
  <DeviceScreen bind:this={screen} {link} {phone} bind:keyboardOpen {empty} />
  {#if phone}
    <!-- Touching the buttons keeps the keyboard open. -->
    <!-- svelte-ignore a11y_no_static_element_interactions -->
    <div
      class="fabs"
      bind:this={fabs}
      style="top:{fabTop}px;{fabAt.x !== null ? `left:${fabAt.x}px` : fabAt.right ? 'right:0' : 'left:0'}"
      onmousedown={(e) => e.preventDefault()}
      onpointerdown={fabDown}
      onpointermove={fabMove}
      onpointerup={fabUp}
      onpointercancel={fabUp}
    >
      <button aria-label="Keyboard" title="Keyboard" aria-pressed={keyboardOpen} disabled={!device} onclick={fabKeyboard}>
        <Icon name="keyboard" />
      </button>
      <button bind:this={menuButton} aria-label="Device controls" title="Device controls" aria-expanded={open} onclick={fabMenu}>
        <Icon name="menu" />
      </button>
    </div>
  {/if}
</div>

{#if link.dialog}
  {#key link.dialog}
    <DeviceDialog
      dialog={link.dialog}
      onanswer={(accept, value) => link.answer(accept, value)}
      onclosedevice={() => link.closeAsking()}
    />
  {/key}
{/if}

<style>
  .devices {
    flex: 1;
    min-width: 0;
    min-height: 0;
    display: flex;
    flex-direction: column;
    outline: none;
  }

  .controls {
    flex-shrink: 0;
  }

  .bar,
  .options,
  .chips {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px;
    padding: 6px 8px 0;
  }

  .address {
    flex: 1 1 110px;
    min-width: 0;
  }

  .picker {
    flex: 0 1 118px;
    min-width: 0;
    padding: 0 4px;
  }

  .options {
    padding-bottom: 6px;
    border-bottom: 1px solid var(--line);
  }

  .options .check {
    margin-right: auto;
    font-size: var(--fs-sm);
  }

  .chips {
    padding-bottom: 6px;
  }

  .chips .on {
    background: var(--accent-soft);
    border-color: var(--accent-line);
    color: var(--accent);
  }

  .note {
    padding: 0 10px 6px;
  }

  /* In the middle of a sentence. */
  .link {
    display: inline;
    white-space: normal;
    text-decoration: underline;
    vertical-align: baseline;
  }

  .status p,
  .error {
    margin: 0;
    padding: 4px 10px;
    font-size: var(--fs-sm);
    overflow-wrap: anywhere;
  }

  .visually-hidden {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip-path: inset(50%);
  }

  :global(html.phone) {
    .devices .link {
      min-height: 0;
    }

    .devices {
      position: fixed;
      left: 0;
      right: 0;
      z-index: 35;
      overflow: hidden;
      background: var(--device-page, var(--canvas));
    }

    .shade {
      position: absolute;
      inset: 0;
      z-index: 6;
      background: oklch(0.24 0.02 255 / 30%);
    }

    .controls {
      position: absolute;
      left: 0;
      right: 0;
      bottom: 0;
      z-index: 7;
      max-height: 100%;
      overflow: auto;
      padding: 10px 0 calc(env(safe-area-inset-bottom) + 10px);
      border-radius: var(--r-lg) var(--r-lg) 0 0;
      background: var(--surface);
      box-shadow: var(--shadow-modal);
      transform: translateY(110%);
      visibility: hidden;
      transition:
        transform 200ms var(--ease-out),
        visibility 0s 200ms;
    }

    .controls.open {
      transform: none;
      visibility: visible;
      /* Visible at once, so that it can take focus. */
      transition: transform 200ms var(--ease-out);
    }

    .leave {
      width: calc(100% - 16px);
      margin: 0 8px;
    }

    .address {
      order: -1;
      flex: 1 0 100%;
      font-size: 16px;
    }

    .picker {
      flex: 1;
      font-size: 16px;
    }

    .options {
      border: 0;
    }

    .options .check {
      flex: 1 0 100%;
    }

    .status,
    .devices > .error {
      position: absolute;
      left: 0;
      right: 0;
      top: env(safe-area-inset-top);
      z-index: 8;
    }

    .devices > .error {
      background: var(--danger-soft);
    }

    .status p {
      background: var(--warn-soft);
    }

    .fabs {
      position: absolute;
      z-index: 5;
      display: flex;
      flex-direction: column;
      gap: 8px;
      touch-action: none;
    }

    .fabs button {
      width: 44px;
      height: 44px;
      padding: 0;
      border-radius: 22px;
      opacity: 0.6;
      touch-action: none;
      box-shadow: var(--shadow-pop);
    }

    .fabs button[aria-pressed='true'],
    .fabs button:focus-visible {
      opacity: 1;
    }

    .fabs button[aria-pressed='true'] {
      background: var(--accent-soft);
      border-color: var(--accent-line);
      color: var(--accent);
    }

    .fabs button:disabled {
      opacity: 0.3;
    }
  }
</style>
