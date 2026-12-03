<script lang="ts">
  // Signs an agent in: runs its own login command as the service user, in a
  // terminal of its own. The agent writes its credentials itself; the hub
  // never reads them. Closing while it runs stops it.
  import { onMount } from 'svelte';
  import { AGENT_LABELS, SIGN_IN_COMMANDS, api, errorMessage, type SignIn } from './api';
  import AgentIcon from './AgentIcon.svelte';
  import TerminalView from './TerminalView.svelte';

  let { tool, onclose }: { tool: string; onclose: () => void } = $props();

  let signIn = $state<SignIn | null>(null);
  let error = $state('');
  let closing = $state(false);

  const label = $derived(AGENT_LABELS[tool] ?? tool);

  onMount(async () => {
    try {
      signIn = await api.startSignIn(tool, 24, 100);
    } catch (e) {
      error = errorMessage(e);
    }
  });

  async function ended() {
    try {
      signIn = await api.signIn(tool);
    } catch (e) {
      error = errorMessage(e);
    }
  }

  async function close() {
    if (closing) return;
    closing = true;
    if (signIn?.running) {
      try {
        await api.stopSignIn(tool);
      } catch {
        // It may have ended meanwhile; closing goes ahead.
      }
    }
    onclose();
  }
</script>

<svelte:window onkeydown={(e) => e.key === 'Escape' && signIn && !signIn.running && close()} />

<div class="backdrop" role="presentation"></div>
<div class="modal card" role="dialog" aria-modal="true" aria-labelledby="sign-in-title">
  <div class="title">
    <AgentIcon {tool} size={22} />
    <h2 id="sign-in-title">Sign in to {label}</h2>
  </div>
  <p class="muted small">
    Runs <span class="mono">{SIGN_IN_COMMANDS[tool]}</span> as the service user. Open the link it shows
    in your browser and enter or paste the code it asks for (Ctrl+Shift+V). {label} keeps the credentials
    itself; the hub never reads them, and this terminal is not logged.
  </p>
  {#if error}<p class="error">{error}</p>{/if}

  <div class="terminal">
    {#if signIn}
      <TerminalView runId={signIn.run} onexit={ended} />
    {:else if !error}
      <p class="muted">Starting…</p>
    {/if}
  </div>

  {#if signIn && !signIn.running}
    {#if signIn.exit_code === 0}
      <p class="ok-text">Sign-in finished. The agent card shows the new state.</p>
    {:else}
      <p class="warn-text">
        Sign-in ended{signIn.exit_code !== null ? ` with exit code ${signIn.exit_code}` : ''}. Close
        and try again if it did not work.
      </p>
    {/if}
  {/if}

  <div class="row">
    {#if signIn?.running}
      <button disabled={closing} onclick={close}>{closing ? 'Stopping…' : 'Cancel sign-in'}</button>
    {:else}
      <button class="primary" disabled={closing} onclick={close}>Close</button>
    {/if}
  </div>
</div>

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    background: rgb(0 0 0 / 45%);
    z-index: 10;
  }

  .modal {
    position: fixed;
    top: 50%;
    left: 50%;
    transform: translate(-50%, -50%);
    width: min(900px, calc(100vw - 32px));
    max-height: calc(100vh - 48px);
    display: flex;
    flex-direction: column;
    gap: 10px;
    overflow: auto;
    z-index: 11;
    margin: 0;
  }

  .title {
    display: flex;
    align-items: center;
    gap: 10px;
  }

  .title h2 {
    margin: 0;
  }

  .terminal {
    height: min(440px, 55vh);
    display: flex;
    flex-direction: column;
  }

  .small {
    font-size: 12.5px;
    margin: 0;
  }

  .ok-text {
    color: var(--ok);
    margin: 0;
  }

  .warn-text {
    color: var(--warn);
    margin: 0;
  }
</style>
