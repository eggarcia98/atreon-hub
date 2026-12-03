<script lang="ts">
  // A small badge that stands for one agent, with its name on hover.
  import { AGENT_LABELS } from './api';

  let { tool, dim = false }: { tool: string; dim?: boolean } = $props();

  const MARKS: Record<string, { text: string; color: string }> = {
    'claude-code': { text: 'Cl', color: '#d97757' },
    codex: { text: 'Cx', color: '#10a37f' },
    opencode: { text: 'Oc', color: '#7a6ff0' },
  };
  const mark = $derived(MARKS[tool] ?? { text: tool.slice(0, 2), color: '#5d6673' });
</script>

<span
  class="icon"
  class:dim
  style:--c={mark.color}
  title={AGENT_LABELS[tool] ?? tool}
  aria-label={AGENT_LABELS[tool] ?? tool}>{mark.text}</span
>

<style>
  .icon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 24px;
    height: 20px;
    border-radius: 5px;
    font-size: 11px;
    font-weight: 700;
    color: #fff;
    background: var(--c);
    letter-spacing: 0.02em;
  }

  .icon.dim {
    background: transparent;
    color: var(--muted);
    border: 1px dashed var(--border);
  }
</style>
