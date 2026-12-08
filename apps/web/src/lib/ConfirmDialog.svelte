<script lang="ts">
  // The page's own confirmation dialog; see confirm.svelte.ts.
  import { confirmation } from './confirm.svelte';

  let confirmButton = $state<HTMLButtonElement | null>(null);
  $effect(() => {
    if (confirmation.pending) confirmButton?.focus();
  });

  function key(e: KeyboardEvent) {
    if (!confirmation.pending || e.key !== 'Escape') return;
    e.preventDefault();
    e.stopPropagation();
    confirmation.pending.resolve(false);
  }
</script>

<svelte:window onkeydowncapture={key} />

{#if confirmation.pending}
  {@const p = confirmation.pending}
  <div class="backdrop confirm-layer" role="presentation" onclick={() => p.resolve(false)}></div>
  <div class="modal confirm-layer" role="alertdialog" aria-modal="true" aria-labelledby="confirm-text">
    <p id="confirm-text">{p.message}</p>
    <div class="modal-actions">
      <button onclick={() => p.resolve(false)}>{p.cancelLabel}</button>
      <button
        bind:this={confirmButton}
        class={p.danger ? 'danger' : 'primary'}
        onclick={() => p.resolve(true)}>{p.confirmLabel}</button
      >
    </div>
  </div>
{/if}

<style>
  /* Above every other window, including the room window. */
  .backdrop.confirm-layer {
    z-index: 40;
  }

  .modal.confirm-layer {
    z-index: 41;
    width: min(440px, calc(100vw - 32px));
  }

  p {
    margin: 0;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }
</style>
