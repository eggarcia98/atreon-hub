<script lang="ts">
  // A dialog the simulated page opened (alert, confirm, prompt or "leave
  // this page?"), answered from here.
  import { untrack } from 'svelte';
  import type { DeviceDialog } from './devices.svelte';

  let {
    dialog,
    onanswer,
    onclosedevice,
    closeLabel = 'Close device',
  }: {
    dialog: DeviceDialog;
    onanswer: (accept: boolean, value: string | null) => void;
    /** A page can ask again and again: closing its device ends that. */
    onclosedevice: () => void;
    closeLabel?: string;
  } = $props();

  let value = $state(untrack(() => dialog.value ?? ''));
  let first = $state<HTMLElement | null>(null);
  $effect(() => first?.focus());

  const leaving = $derived(dialog.kind === 'beforeunload');
  const accept = () => onanswer(true, dialog.kind === 'prompt' ? value : null);
  const dismiss = () => onanswer(dialog.kind === 'alert', null);

  function key(e: KeyboardEvent) {
    if (e.key !== 'Escape') return;
    e.preventDefault();
    e.stopPropagation();
    dismiss();
  }
</script>

<svelte:window onkeydowncapture={key} />

<div class="backdrop layer" role="presentation"></div>
<div class="modal layer" role="alertdialog" aria-modal="true" aria-labelledby="device-dialog-title" aria-describedby="device-dialog-text">
  <h2 id="device-dialog-title">{leaving ? 'Leave this page?' : 'The page says'}</h2>
  <p id="device-dialog-text">{dialog.message || (leaving ? 'Changes you made may not be saved.' : '')}</p>
  <form
    onsubmit={(e) => {
      e.preventDefault();
      accept();
    }}
  >
    {#if dialog.kind === 'prompt'}
      <input bind:this={first} bind:value aria-label="Answer" />
    {/if}
    <div class="modal-actions">
      <button type="button" class="ghost close" onclick={onclosedevice}>{closeLabel}</button>
      {#if dialog.kind !== 'alert'}
        <button type="button" onclick={dismiss}>{leaving ? 'Stay' : 'Cancel'}</button>
      {/if}
      {#if dialog.kind === 'prompt'}
        <button class="primary">OK</button>
      {:else}
        <button bind:this={first} class="primary">{leaving ? 'Leave' : 'OK'}</button>
      {/if}
    </div>
  </form>
</div>

<style>
  .backdrop.layer {
    z-index: 38;
  }

  .modal.layer {
    z-index: 39;
    --modal-width: 440px;
  }

  p {
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }

  .close {
    margin-right: auto;
  }

  input {
    width: 100%;
    margin-top: 10px;
  }
</style>
