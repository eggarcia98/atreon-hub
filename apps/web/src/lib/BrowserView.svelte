<script lang="ts">
  // The room's desktop browser, shown in its Browser tab: a toolbar over the
  // page. Leaving the tab keeps the browser running; Close browser ends it.
  import { onMount } from 'svelte';
  import { writeClipboard } from './clipboard';
  import DeviceDialog from './DeviceDialog.svelte';
  import DeviceScreen from './DeviceScreen.svelte';
  import { DeviceLink } from './devices.svelte';
  import Icon from './Icon.svelte';
  import { layout } from './layout.svelte';
  import { go } from './router.svelte';

  let { room }: { room: number } = $props();

  // One view per room: the parent keys it by room.
  // svelte-ignore state_referenced_locally
  const link = new DeviceLink(room, 'browser');

  const snapshot = $derived(link.state);
  const device = $derived(link.device);

  let screen = $state<DeviceScreen>();
  let addressField = $state<HTMLInputElement>();
  let address = $state('');
  let editing = $state(false);
  let keyboardOpen = $state(false);

  $effect(() => {
    const url = device?.url ?? '';
    if (!editing) address = url === 'about:blank' ? '' : url;
  });

  // ----- actions ---------------------------------------------------------------

  function open(url: string) {
    link.error = '';
    link.openDevice('desktop', url);
  }

  function submit(e: SubmitEvent) {
    e.preventDefault();
    (document.activeElement as HTMLElement | null)?.blur();
    link.error = '';
    if (!device) return open(address.trim());
    link.send({ t: 'go', url: address.trim() });
    if (!layout.phone) screen?.focusScreen();
  }

  function act(t: 'back' | 'forward' | 'reload' | 'close' | 'copy') {
    link.error = '';
    link.send({ t });
  }

  function toAddress() {
    addressField?.focus();
    addressField?.select();
  }

  // ----- copy ------------------------------------------------------------------

  /** Text this browser refused to put on the clipboard without a click. */
  let pending = $state<string | null>(null);
  let copied = $state(false);
  let copiedTimer: ReturnType<typeof setTimeout> | undefined;

  async function copy(text: string) {
    if (!text) return;
    const focused = document.activeElement as HTMLElement | null;
    const ok = await writeClipboard(text, () => focused?.focus({ preventScroll: true }));
    pending = ok ? null : text;
    copied = ok;
    clearTimeout(copiedTimer);
    if (ok) copiedTimer = setTimeout(() => (copied = false), 1500);
  }

  // A dialog takes the focus; give it back to the page.
  let asked = false;
  $effect(() => {
    if (link.dialog) asked = true;
    else if (asked) {
      asked = false;
      if (!layout.phone) screen?.focusScreen();
    }
  });

  onMount(() => {
    link.oncopied = (text) => void copy(text);
    link.open();
    return () => {
      clearTimeout(copiedTimer);
      link.destroy();
    };
  });
</script>

{#snippet empty()}
  {#if !snapshot}
    <p><span class="spinner"></span></p>
    <p>Connecting…</p>
  {:else if !snapshot.installed}
    <p>Google Chrome is not installed on this server.</p>
    <button onclick={() => go('/integrations')}>Open Integrations</button>
  {:else}
    <p>This room has no browser open.</p>
    <button class="primary" disabled={!link.connected} onclick={() => open(address.trim())}>Open browser</button>
  {/if}
{/snippet}

<div class="browser">
  <!-- Touching a button keeps the focus, and with it the on-screen keyboard. -->
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div
    class="toolbar"
    onmousedown={(e) => {
      // Not while the address has it: leaving that shows the page's address again.
      if (e.target !== addressField && document.activeElement !== addressField) e.preventDefault();
    }}
  >
    <button class="icon" title="Back (Alt+Left)" aria-label="Back" disabled={!device} onclick={() => act('back')}>
      <Icon name="arrow-left" />
    </button>
    <button class="icon" title="Forward (Alt+Right)" aria-label="Forward" disabled={!device} onclick={() => act('forward')}>
      <Icon name="arrow-right" />
    </button>
    <button class="icon" title="Reload (Ctrl+R)" aria-label="Reload" disabled={!device} onclick={() => act('reload')}>
      <Icon name="refresh" />
    </button>
    <form class="address" onsubmit={submit}>
      <input
        bind:this={addressField}
        bind:value={address}
        type="text"
        inputmode="url"
        enterkeyhint="go"
        autocapitalize="off"
        autocomplete="off"
        spellcheck="false"
        placeholder="Address"
        aria-label="Address"
        onfocus={() => (editing = true)}
        onblur={() => (editing = false)}
      />
    </form>
    <button class="icon" title="Copy the page's selection" aria-label="Copy the page's selection" disabled={!device} onclick={() => act('copy')}>
      <Icon name="clipboard" />
    </button>
    {#if layout.phone}
      <button
        class="icon"
        title="Keyboard"
        aria-label="Keyboard"
        aria-pressed={keyboardOpen}
        disabled={!device}
        onclick={() => screen?.toggleKeyboard(!keyboardOpen)}
      >
        <Icon name="keyboard" />
      </button>
    {/if}
    <button class="small close" disabled={!device} onclick={() => act('close')}>Close browser</button>
  </div>
  <div role="status">
    {#if snapshot && !link.connected}<p class="note warn-text">Disconnected. Retrying…</p>{/if}
  </div>
  <!-- Over the page: taking room from it would resize the page at each copy. -->
  <div class="over" role="status">
    {#if copied}<p class="note muted">Copied.</p>{/if}
    {#if pending !== null}
      <button class="small" onclick={() => pending !== null && copy(pending)}>Copy to clipboard</button>
    {/if}
  </div>
  {#if link.error}<p class="note error" role="alert">{link.error}</p>{/if}
  <DeviceScreen
    bind:this={screen}
    {link}
    phone={layout.phone}
    bind:keyboardOpen
    {empty}
    desktop
    onaddress={toAddress}
  />
</div>

{#if link.dialog}
  {#key link.dialog}
    <DeviceDialog
      dialog={link.dialog}
      closeLabel="Close browser"
      onanswer={(accept, value) => link.answer(accept, value)}
      onclosedevice={() => link.closeAsking()}
    />
  {/key}
{/if}

<style>
  .browser {
    position: absolute;
    inset: 0;
    display: flex;
    flex-direction: column;
    background: var(--surface);
    border: 1px solid var(--line);
    border-radius: var(--r-md);
    overflow: hidden;
  }

  .toolbar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px;
    padding: 4px 8px;
    border-bottom: 1px solid var(--line);
    flex-shrink: 0;
  }

  .address {
    flex: 1 1 140px;
    min-width: 0;
    display: flex;
  }

  .address input {
    width: 100%;
  }

  .note {
    margin: 0;
    padding: 4px 10px;
    font-size: var(--fs-sm);
    overflow-wrap: anywhere;
  }

  .over {
    position: absolute;
    bottom: 12px;
    left: 50%;
    z-index: 1;
    transform: translateX(-50%);
  }

  .over .note {
    background: var(--surface);
    border: 1px solid var(--line);
    border-radius: var(--r-md);
  }

  .icon[aria-pressed='true'] {
    background: var(--accent-soft);
    color: var(--accent);
  }

  :global(html.phone) {
    .address {
      order: -1;
      flex: 1 0 100%;
    }

    .address input {
      font-size: 16px;
    }

    .close {
      margin-left: auto;
    }
  }
</style>
