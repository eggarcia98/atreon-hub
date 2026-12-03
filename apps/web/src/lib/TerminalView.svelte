<script lang="ts">
  // Live terminal for one run, over the terminal WebSocket.
  // The server sends a snapshot (the current screen) and then live output.
  // Only the controlling client may type and resize; others watch. When no
  // client is in control, this one takes control and focus by itself, so the
  // operator can type at once; taking it from another client stays explicit.
  // The view fills its parent, which sets the height. With `autofocus` off
  // (the console beside an agent) it takes the keyboard only when clicked.
  import { onDestroy, onMount } from 'svelte';
  import { FitAddon } from '@xterm/addon-fit';
  import { Terminal } from '@xterm/xterm';
  import '@xterm/xterm/css/xterm.css';
  import { terminalAuthMessage, terminalUrl } from './api';

  // `bare` drops the status bar: a small notice appears over the terminal
  // only when this client is not in control. `edge` rounds only the corners
  // on that side, to join two terminals into one surface.
  let {
    runId,
    onexit,
    autofocus = true,
    bare = false,
    edge = 'all',
  }: {
    runId: string;
    onexit?: () => void;
    autofocus?: boolean;
    bare?: boolean;
    edge?: 'all' | 'top' | 'bottom';
  } = $props();

  type Controller = 'me' | 'other' | null;
  type Outcome = { state: string; exit_code: number | null; exit_signal: number | null };

  let container: HTMLDivElement;
  let term: Terminal;
  let fit: FitAddon;
  let socket: WebSocket | null = null;
  let observer: ResizeObserver | null = null;
  let reconnectTimer: ReturnType<typeof setTimeout> | undefined;
  let resizeTimer: ReturnType<typeof setTimeout> | undefined;
  let disposed = false;

  let controller = $state<Controller>(null);
  let outcome = $state<Outcome | null>(null);
  let connected = $state(false);
  let notice = $state('');

  const encoder = new TextEncoder();

  function fromBase64(data: string): Uint8Array {
    const binary = atob(data);
    const bytes = new Uint8Array(binary.length);
    for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i);
    return bytes;
  }

  function toBase64(bytes: Uint8Array): string {
    let binary = '';
    for (const b of bytes) binary += String.fromCharCode(b);
    return btoa(binary);
  }

  function send(message: object) {
    if (socket?.readyState === WebSocket.OPEN) socket.send(JSON.stringify(message));
  }

  /** As controller, size the remote terminal to fit this window. */
  function sendFit() {
    if (controller !== 'me') return;
    const dims = fit.proposeDimensions();
    if (!dims || !Number.isFinite(dims.cols) || !Number.isFinite(dims.rows)) return;
    const cols = Math.max(2, Math.floor(dims.cols));
    const rows = Math.max(2, Math.floor(dims.rows));
    if (cols !== term.cols || rows !== term.rows) term.resize(cols, rows);
    send({ type: 'resize', rows, cols });
  }

  function connect() {
    if (disposed) return;
    const ws = new WebSocket(terminalUrl(runId));
    socket = ws;
    ws.onopen = () => ws.send(terminalAuthMessage());
    ws.onmessage = (event) => {
      const m = JSON.parse(event.data as string);
      switch (m.type) {
        case 'snapshot':
          connected = true;
          notice = '';
          term.reset();
          term.resize(m.cols, m.rows);
          term.write(fromBase64(m.data));
          controller = m.controller;
          outcome = m.outcome;
          claimIfFree();
          if (controller === 'me' && autofocus) term.focus();
          break;
        case 'output':
          term.write(fromBase64(m.data));
          break;
        case 'resized':
          if (controller !== 'me') term.resize(m.cols, m.rows);
          break;
        case 'control':
          controller = m.controller;
          if (controller === 'me') {
            sendFit();
            if (autofocus) term.focus();
          }
          claimIfFree();
          break;
        case 'exited':
          outcome = m.outcome;
          controller = null;
          onexit?.();
          break;
        case 'error':
          notice = m.message;
          break;
      }
    };
    ws.onclose = () => {
      connected = false;
      socket = null;
      // Reconnect for a fresh snapshot unless the run has ended. This also
      // recovers when the server dropped us for falling behind.
      if (!disposed && !outcome) {
        reconnectTimer = setTimeout(connect, 1500);
      }
    };
  }

  function takeControl() {
    send({ type: 'take_control' });
  }

  /** Takes control when nobody has it and the run is still live. */
  function claimIfFree() {
    if (controller === null && !outcome) takeControl();
  }

  onMount(() => {
    term = new Terminal({
      cursorBlink: true,
      scrollback: 5000,
      fontFamily: "ui-monospace, 'SF Mono', Menlo, monospace",
      fontSize: 13,
      theme: { background: '#15181d' },
    });
    fit = new FitAddon();
    term.loadAddon(fit);
    term.open(container);
    term.onData((data) => {
      if (controller === 'me') send({ type: 'input', data: toBase64(encoder.encode(data)) });
    });
    term.onBinary((data) => {
      if (controller !== 'me') return;
      const bytes = Uint8Array.from(data, (c) => c.charCodeAt(0) & 0xff);
      send({ type: 'input', data: toBase64(bytes) });
    });
    observer = new ResizeObserver(() => {
      clearTimeout(resizeTimer);
      resizeTimer = setTimeout(sendFit, 150);
    });
    observer.observe(container);
    connect();
  });

  onDestroy(() => {
    disposed = true;
    clearTimeout(reconnectTimer);
    clearTimeout(resizeTimer);
    observer?.disconnect();
    socket?.close();
    term?.dispose();
  });
</script>

<div class="view">
  {#if !bare}
    <div class="toolbar">
      {#if outcome}
        <span class="badge"
          >ended: {outcome.state}{outcome.exit_code !== null ? ` (${outcome.exit_code})` : ''}</span
        >
      {:else if !connected}
        <span class="badge warn">reconnecting…</span>
      {:else if controller === 'me'}
        <span class="badge ok">you are in control</span>
      {:else}
        <span class="badge">{controller === 'other' ? 'another client is in control' : 'watching'}</span>
        <button class="primary" onclick={takeControl}>Take control</button>
      {/if}
      {#if notice}<span class="error">{notice}</span>{/if}
    </div>
  {/if}
  <div class="terminal edge-{edge}" bind:this={container}></div>
  {#if bare && !outcome && (!connected || controller !== 'me' || notice)}
    <div class="float">
      {#if notice}
        <span class="error">{notice}</span>
      {:else if !connected}
        reconnecting…
      {:else}
        {controller === 'other' ? 'Another client is typing here' : 'Watching'}
        <button class="link" onclick={takeControl}>Take control</button>
      {/if}
    </div>
  {/if}
</div>

<style>
  .view {
    height: 100%;
    display: flex;
    flex-direction: column;
    position: relative;
  }

  .toolbar {
    display: flex;
    align-items: center;
    gap: 10px;
    margin-bottom: 6px;
    min-height: 30px;
  }

  .terminal {
    flex: 1;
    min-height: 0;
    background: var(--term-bg);
    border-radius: 6px;
    padding: 6px;
    overflow: hidden;
  }

  .terminal.edge-top {
    border-radius: 6px 6px 0 0;
  }

  .terminal.edge-bottom {
    border-radius: 0 0 6px 6px;
  }

  .float {
    position: absolute;
    top: 6px;
    right: 10px;
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: 12px;
    color: #9aa3ae;
    background: rgba(21, 24, 29, 0.9);
    border: 1px solid #2d333b;
    border-radius: 999px;
    padding: 2px 10px;
  }

  .link {
    border: none;
    background: none;
    padding: 0;
    color: #5b8ff0;
    font-size: 12px;
  }
</style>
