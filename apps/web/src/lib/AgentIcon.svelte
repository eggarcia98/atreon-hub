<script lang="ts">
  // The agent's own logo, with its name on hover. `dim` shows it greyed
  // out, for an agent that is not installed.
  import { AGENT_LABELS } from './api';
  import { AGENT_LOGOS } from './agentLogos';

  let { tool, dim = false, size = 18 }: { tool: string; dim?: boolean; size?: number } = $props();

  const logo = $derived(AGENT_LOGOS[tool]);
  const label = $derived(AGENT_LABELS[tool] ?? tool);
</script>

<span class="icon" class:dim title={label} aria-label={label} role="img">
  {#if logo}
    <svg viewBox="0 0 24 24" width={size} height={size} aria-hidden="true">
      <path
        d={logo.path}
        fill={logo.color}
        fill-rule={logo.evenOdd ? 'evenodd' : undefined}
        clip-rule={logo.evenOdd ? 'evenodd' : undefined}
      />
    </svg>
  {:else}
    <span class="text">{label.slice(0, 2)}</span>
  {/if}
</span>

<style>
  .icon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    vertical-align: middle;
    color: var(--text);
  }

  .icon.dim {
    opacity: 0.35;
    filter: grayscale(1);
  }

  .text {
    font-size: 11px;
    font-weight: 700;
    color: var(--muted);
  }
</style>
