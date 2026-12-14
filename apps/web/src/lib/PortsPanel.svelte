<script lang="ts">
  // The ports the room in view listens on, at the bottom of the left panel.
  // In the desktop app each one can be forwarded to the same port on this
  // computer, to open it in a local browser; in a browser, the panel gives
  // the ssh command instead.
  import { api, errorMessage, isConnectionError, type RoomPort } from './api';
  import { ask } from './confirm.svelte';
  import {
    closeForward,
    forwardPort,
    inDesktop,
    listForwards,
    sshCommand,
    type Forward,
  } from './forwards';
  import { layout } from './layout.svelte';
  import Icon from './Icon.svelte';

  let { room, standalone = false }: { room: number | undefined; standalone?: boolean } = $props();

  const OPEN_KEY = 'atreon.ports.open';
  let open = $state(localStorage.getItem(OPEN_KEY) !== 'false');
  const expanded = $derived(standalone || open);
  let ports = $state<RoomPort[]>([]);
  let forwards = $state<Forward[]>([]);
  let error = $state('');
  let busy = $state<number | null>(null);
  let copied = $state<number | null>(null);
  const desktop = inDesktop();

  function toggle() {
    open = !open;
    localStorage.setItem(OPEN_KEY, String(open));
  }

  async function refresh(id: number) {
    try {
      const [got, fw] = await Promise.all([api.ports(id), desktop ? listForwards() : []]);
      if (id !== room) return;
      ports = got;
      forwards = fw;
      error = '';
    } catch (e) {
      if (id === room && !isConnectionError(e)) error = errorMessage(e);
    }
  }

  $effect(() => {
    const id = room;
    ports = [];
    error = '';
    if (id === undefined || !expanded) return;
    void refresh(id);
    const timer = setInterval(() => {
      if (document.visibilityState === 'visible') void refresh(id);
    }, 5000);
    return () => clearInterval(timer);
  });

  // One row per port, even when it listens on several addresses.
  const rows = $derived.by(() => {
    const by = new Map<number, RoomPort & { addresses: string[] }>();
    for (const p of ports) {
      const row = by.get(p.port);
      if (row) row.addresses.push(p.address);
      else by.set(p.port, { ...p, addresses: [p.address] });
    }
    return [...by.values()];
  });
  const forwardOf = (port: number) => forwards.find((f) => f.remote === port);
  const others = $derived(forwards.filter((f) => !ports.some((p) => p.port === f.remote)));

  async function forward(port: number) {
    busy = port;
    error = '';
    try {
      try {
        await forwardPort(port);
      } catch (e) {
        const message = errorMessage(e);
        if (!/already in use/.test(message)) throw e;
        const alt = port + 10000 <= 65535 ? port + 10000 : port - 10000;
        const ok = await ask(`Port ${port} is already in use on this computer. Forward it to local port ${alt} instead?`, {
          confirmLabel: `Use ${alt}`,
        });
        if (!ok) return;
        await forwardPort(port, alt);
      }
      if (room !== undefined) await refresh(room);
    } catch (e) {
      error = errorMessage(e);
    } finally {
      busy = null;
    }
  }

  async function stop(local: number) {
    try {
      await closeForward(local);
      forwards = forwards.filter((f) => f.local !== local);
    } catch (e) {
      error = errorMessage(e);
    }
  }

  async function copy(port: number) {
    try {
      await navigator.clipboard.writeText(sshCommand(port));
      copied = port;
      setTimeout(() => (copied = copied === port ? null : copied), 1500);
    } catch {
      error = `Run: ${sshCommand(port)}`;
    }
  }

  const loopbackOnly = (a: string[]) => a.every((x) => x === '127.0.0.1' || x === '::1');
</script>

{#snippet forwarded(f: Forward)}
  <a class="local" href="http://127.0.0.1:{f.local}/" target="_blank" rel="noopener noreferrer" title="Open in your browser">
    localhost:{f.local}<Icon name="external" size={12} />
  </a>
  <button class="mini" title="Stop forwarding" aria-label="Stop forwarding port {f.local}" onclick={() => stop(f.local)}>
    <Icon name="x" size={12} />
  </button>
{/snippet}

{#if room !== undefined}
  <section class="ports" class:standalone aria-label="Listening ports">
    {#if !standalone}
      <button class="head" onclick={toggle} aria-expanded={open}>
        <Icon name={open ? 'chevron-down' : 'chevron-right'} size={14} />
        <span>Ports</span>
        <span class="count">#{room}</span>
      </button>
    {/if}
    {#if expanded}
      <div class="body">
        {#if error}<p class="error small">{error}</p>{/if}
        {#each rows as p (p.port)}
          {@const f = forwardOf(p.port)}
          <div class="row" title={`${p.command}\nPID ${p.pid} · listening on ${p.addresses.join(', ')}`}>
            <span class="port mono">{p.port}</span>
            <span class="proc">{p.process}</span>
            {#if !loopbackOnly(p.addresses)}
              <span class="exposed" title="Open to the network: it listens on {p.addresses.join(', ')}, so other machines that reach the server can open it without the tunnel. To keep it private, start it on 127.0.0.1 (for Next.js: next dev -H 127.0.0.1).">
                <Icon name="alert" size={12} />
              </span>
            {/if}
            <span class="act">
              {#if f}
                {@render forwarded(f)}
              {:else if desktop}
                <button class="mini text" disabled={busy !== null} onclick={() => forward(p.port)}>
                  {busy === p.port ? 'Forwarding…' : 'Forward'}
                </button>
              {:else if !layout.phone}
                <button class="mini text" title={sshCommand(p.port)} onclick={() => copy(p.port)}>
                  {copied === p.port ? 'Copied' : 'Copy ssh'}
                </button>
              {/if}
            </span>
          </div>
        {:else}
          {#if !error}<p class="muted small">No ports open in this room.</p>{/if}
        {/each}
        {#if others.length}
          <p class="sub">Other forwards</p>
          {#each others as f (f.local)}
            <div class="row">
              <span class="port mono">{f.remote}</span>
              <span class="proc muted">not in this room</span>
              <span class="act">{@render forwarded(f)}</span>
            </div>
          {/each}
        {/if}
      </div>
    {/if}
  </section>
{/if}

<style>
  .ports {
    border-top: 1px solid var(--line);
    padding: 4px 8px 6px;
    flex-shrink: 0;
  }

  .ports.standalone {
    border-top: none;
  }

  .standalone .body {
    max-height: none;
  }

  .standalone .row {
    min-height: 44px;
  }

  .head {
    display: flex;
    align-items: center;
    gap: 6px;
    width: 100%;
    height: 28px;
    padding: 0 4px;
    border: none;
    background: transparent;
    box-shadow: none;
    justify-content: flex-start;
    font-size: var(--fs-xs);
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.04em;
    color: var(--ink-3);
  }

  .count {
    margin-left: auto;
    font-weight: 400;
    text-transform: none;
  }

  .body {
    max-height: 220px;
    overflow: auto;
  }

  .row {
    display: flex;
    align-items: center;
    gap: 8px;
    height: 28px;
    padding: 0 4px;
    border-radius: var(--r-sm);
    font-size: var(--fs-sm);
  }

  .row:hover {
    background: var(--chrome-hover);
  }

  .port {
    min-width: 42px;
    color: var(--ink);
  }

  .proc {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--ink-3);
  }

  .exposed {
    color: var(--warn, var(--ink-3));
    display: inline-flex;
  }

  .act {
    display: flex;
    align-items: center;
    gap: 2px;
    flex-shrink: 0;
  }

  .local {
    display: inline-flex;
    align-items: center;
    gap: 3px;
    font-size: var(--fs-xs);
    color: var(--accent);
  }

  .mini {
    height: 22px;
    min-width: 22px;
    padding: 0 4px;
    font-size: var(--fs-xs);
  }

  .mini.text {
    padding: 0 8px;
  }

  .sub {
    margin: 6px 4px 2px;
    font-size: var(--fs-xs);
    color: var(--ink-3);
  }

  p {
    margin: 4px;
  }
</style>
