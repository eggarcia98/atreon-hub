<script lang="ts">
  // Installs an agent: runs its vendor's official installer as the service
  // user, in a terminal of its own. Nothing needs root; the agent goes into
  // the service user's home. Closing while it runs stops it.
  // Google Chrome, for the device simulator and the room browser, is the exception: it is
  // installed for the whole server, through sudo.
  import { onMount } from 'svelte';
  import { AGENT_LABELS, INSTALLERS, api, errorMessage, type SignIn } from './api';
  import AgentIcon from './AgentIcon.svelte';
  import { ask } from './confirm.svelte';
  import Icon from './Icon.svelte';
  import TerminalView from './TerminalView.svelte';

  let {
    tool,
    onclose,
    feature = 'device simulator',
  }: {
    tool: string;
    onclose: () => void;
    /** What Chrome is installed for. */
    feature?: string;
  } = $props();

  let install = $state<SignIn | null>(null);
  let error = $state('');
  let closing = $state(false);

  const chrome = $derived(tool === 'google-chrome');
  const label = $derived(chrome ? 'Google Chrome' : (AGENT_LABELS[tool] ?? tool));
  const installer = $derived(INSTALLERS[tool]);

  onMount(async () => {
    try {
      install = await api.startInstall(tool, 24, 100);
    } catch (e) {
      error = errorMessage(e);
    }
  });

  async function ended() {
    try {
      install = await api.install(tool);
    } catch (e) {
      error = errorMessage(e);
    }
  }

  async function close() {
    if (closing) return;
    if (chrome && install?.running) {
      const ok = await ask('Stop installing Chrome? Interrupting apt can leave the package half-configured.', {
        confirmLabel: 'Stop install',
        cancelLabel: 'Keep installing',
        danger: true,
      });
      if (!ok || closing) return;
    }
    closing = true;
    if (install?.running) {
      try {
        await api.stopInstall(tool);
      } catch {
        // It may have ended meanwhile; closing goes ahead.
      }
    }
    onclose();
  }
</script>

<svelte:window onkeydown={(e) => e.key === 'Escape' && install && !install.running && close()} />

<div class="backdrop" role="presentation"></div>
<div class="modal" role="dialog" aria-modal="true" aria-labelledby="install-title">
  <div class="title">
    {#if chrome}<Icon name="download" size={20} />{:else}<AgentIcon {tool} size={22} />{/if}
    <h2 id="install-title">Install {label}</h2>
  </div>
  {#if chrome}
    <p class="muted small">
      Downloads Google's Chrome package from <span class="mono">dl.google.com</span> and installs it for the
      whole server. <span class="mono">sudo</span> asks for the service user's password in the terminal below;
      Atreon does not store it.
    </p>
    <details class="small">
      <summary>No sudo for the service user?</summary>
      <p class="muted small">Run these on the server as a user who has it:</p>
      <pre class="mono">curl -fLo /tmp/chrome.deb https://dl.google.com/linux/direct/google-chrome-stable_current_amd64.deb
sudo apt install /tmp/chrome.deb</pre>
    </details>
  {:else}
    <p class="muted small">
      Downloads <span class="mono">{installer?.url}</span>, {label}'s official installer, and runs it as the
      service user, without root. It puts the command in <span class="mono">{installer?.target}</span>; then
      sign in from the agent card.
    </p>
  {/if}
  {#if error}<p class="error">{error}</p>{/if}

  <div class="terminal">
    {#if install}
      <TerminalView runId={install.run} onexit={ended} onover={ended} />
    {:else if !error}
      <p class="muted">Starting…</p>
    {/if}
  </div>

  {#if install && !install.running}
    {#if install.exit_code === 0}
      <p class="ok-text">
        Installed. Close this window and {chrome ? `turn the ${feature} on` : 'sign in from the agent card'}.
      </p>
    {:else}
      <p class="warn-text">
        The installer ended{install.exit_code !== null ? ` with exit code ${install.exit_code}` : ''}. Read its
        output above; close and try again once the cause is fixed.
      </p>
    {/if}
  {/if}

  <div class="row">
    {#if install?.running}
      <button disabled={closing} onclick={close}>{closing ? 'Stopping…' : 'Cancel install'}</button>
    {:else}
      <button class="primary" disabled={closing} onclick={close}>Close</button>
    {/if}
  </div>
</div>

<style>
  .modal {
    --modal-width: 900px;
    display: flex;
    flex-direction: column;
    gap: 10px;
    max-height: calc(100vh - 48px);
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
    font-size: var(--fs-sm);
    margin: 0;
  }

  details summary {
    cursor: pointer;
    color: var(--ink-2);
  }

  pre {
    margin: 4px 0 0;
    padding: 8px 10px;
    border-radius: var(--r-sm);
    background: var(--chrome);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    user-select: all;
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
