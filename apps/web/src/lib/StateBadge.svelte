<script lang="ts" module>
  export type Tone = 'live' | 'ok' | 'warn' | 'bad' | 'idle';

  const LIVE = ['running', 'starting', 'provisioning', 'cloning', 'removing'];
  const OK = ['ready', 'succeeded', 'created'];
  const WARN = ['pending', 'stopped'];
  const BAD = ['provision_failed', 'failed', 'interrupted', 'clone_failed'];

  export function toneOf(state: string): Tone {
    if (LIVE.includes(state)) return 'live';
    if (OK.includes(state)) return 'ok';
    if (WARN.includes(state)) return 'warn';
    if (BAD.includes(state)) return 'bad';
    return 'idle';
  }

  const LABELS: Record<string, string> = {
    provision_failed: 'Setup failed',
    provisioning: 'Setting up',
    clone_failed: 'Clone failed',
  };

  export function stateLabel(state: string): string {
    const label = LABELS[state] ?? state.replace(/_/g, ' ');
    return label.charAt(0).toUpperCase() + label.slice(1);
  }
</script>

<script lang="ts">
  // A state as a coloured dot and a short label; `dot` shows only the dot,
  // with the label as its tooltip and accessible name.
  let { state, dot = false }: { state: string; dot?: boolean } = $props();

  const tone = $derived(toneOf(state));
  const label = $derived(stateLabel(state));
</script>

{#if dot}
  <span class="dot {tone}" title={label} role="img" aria-label={label}></span>
{:else}
  <span class="state {tone}"><span class="dot {tone}" aria-hidden="true"></span>{label}</span>
{/if}

<style>
  .state {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: var(--fs-sm);
    color: var(--ink-2);
    white-space: nowrap;
  }

  .state.bad {
    color: var(--danger);
  }

  .dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    flex-shrink: 0;
    background: var(--line-strong);
    display: inline-block;
  }

  .dot.ok {
    background: var(--ok);
  }

  .dot.warn {
    background: var(--warn-dot);
  }

  .dot.bad {
    background: var(--danger);
  }

  .dot.live {
    background: var(--accent);
    box-shadow: 0 0 0 0 oklch(0.5 0.085 195 / 45%);
    animation: breathe 2.4s var(--ease-out) infinite;
  }

  @keyframes breathe {
    0% {
      box-shadow: 0 0 0 0 oklch(0.5 0.085 195 / 40%);
    }
    70%,
    100% {
      box-shadow: 0 0 0 5px oklch(0.5 0.085 195 / 0%);
    }
  }
</style>
