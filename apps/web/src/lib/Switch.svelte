<script lang="ts">
  // An on/off switch: a button with role="switch", so keyboards and screen
  // readers treat it as a toggle. The parent owns the state and changes it
  // in `onchange`.
  let {
    checked,
    label,
    disabled = false,
    busy = false,
    onchange,
  }: {
    checked: boolean;
    /** Accessible name, such as "Turn planner on". */
    label: string;
    disabled?: boolean;
    /** A change is being saved: the switch waits. */
    busy?: boolean;
    onchange: (next: boolean) => void;
  } = $props();
</script>

<button
  type="button"
  class="switch"
  class:on={checked}
  class:busy
  role="switch"
  aria-checked={checked}
  aria-label={label}
  title={label}
  disabled={disabled || busy}
  onclick={() => onchange(!checked)}
>
  <span class="knob" aria-hidden="true"></span>
</button>

<style>
  .switch {
    position: relative;
    flex: none;
    width: 34px;
    height: 20px;
    padding: 0;
    border-radius: 999px;
    border: 1px solid var(--line-strong);
    background: var(--chrome);
    box-shadow: none;
    transition:
      background 140ms var(--ease-out, ease-out),
      border-color 140ms var(--ease-out, ease-out);
  }

  .switch:hover:not(:disabled) {
    background: var(--chrome-hover);
  }

  .switch.on {
    background: var(--accent);
    border-color: var(--accent);
  }

  .switch.on:hover:not(:disabled) {
    background: var(--accent-hover);
  }

  .knob {
    position: absolute;
    top: 2px;
    left: 2px;
    width: 14px;
    height: 14px;
    border-radius: 50%;
    background: var(--surface);
    box-shadow: 0 1px 2px oklch(0.24 0.02 255 / 25%);
    transition: transform 140ms var(--ease-out, ease-out);
  }

  .switch.on .knob {
    transform: translateX(14px);
  }

  .switch:disabled {
    opacity: 0.55;
    cursor: default;
  }

  .switch.busy {
    opacity: 0.75;
    cursor: progress;
  }

  @media (prefers-reduced-motion: reduce) {
    .switch,
    .knob {
      transition: none;
    }
  }

  /* Phone: a larger touch target around the same switch. */
  :global(html.phone) .switch {
    width: 44px;
    height: 26px;
  }

  :global(html.phone) .knob {
    width: 20px;
    height: 20px;
  }

  :global(html.phone) .switch.on .knob {
    transform: translateX(18px);
  }
</style>
