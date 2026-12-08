<script lang="ts">
  // What to ask a room's agent, at the bottom of the session's side panel.
  // A click copies the request, ready to paste into the agent. Agents
  // already know the commands from their instructions and managed skills.
  import Icon from './Icon.svelte';

  const KEY = 'atreon.cheatsheet.open';
  const items: { topic: string; ask: string; command: string }[] = [
    { topic: 'Plan', ask: 'Update the plan', command: 'atreon plan' },
    { topic: 'Next steps', ask: 'Leave the next steps', command: 'atreon plan next' },
    { topic: 'Finding', ask: 'Record this as a finding', command: 'atreon finding' },
    { topic: 'Azure', ask: 'Read the work item', command: 'atreon azure' },
  ];

  let open = $state(localStorage.getItem(KEY) !== 'false');
  let copied = $state<string | null>(null);

  function toggle(e: Event) {
    open = (e.currentTarget as HTMLDetailsElement).open;
    try {
      localStorage.setItem(KEY, String(open));
    } catch {
      // Kept until reload.
    }
  }

  async function copy(text: string) {
    try {
      await navigator.clipboard.writeText(text);
      copied = text;
      setTimeout(() => (copied = copied === text ? null : copied), 1500);
    } catch {
      // The browser refused; the text stays visible to copy by hand.
    }
  }
</script>

<details class="cheat" {open} ontoggle={toggle}>
  <summary>
    <Icon name="chevron-right" size={12} />
    Ask the agent
  </summary>
  <ul>
    {#each items as item (item.topic)}
      <li>
        <button class="row" title="Copy the request" onclick={() => copy(item.ask)}>
          <span class="head">
            <span class="topic">{item.topic}</span>
            <span class="sep" aria-hidden="true">–</span>
            <code class="cmd">{item.command}</code>
          </span>
          <span class="ask">
            {#if copied === item.ask}
              <span class="done"><Icon name="check" size={12} /> Copied</span>
            {:else}
              “{item.ask}”
            {/if}
          </span>
        </button>
      </li>
    {/each}
  </ul>
</details>

<style>
  .cheat {
    flex-shrink: 0;
    min-width: 0;
    border-top: 1px solid var(--line);
    background: var(--sunken);
  }

  summary {
    display: flex;
    align-items: center;
    gap: 6px;
    height: 32px;
    padding: 0 12px;
    list-style: none;
    cursor: pointer;
    font-size: var(--fs-sm);
    font-weight: 600;
    color: var(--ink-2);
    user-select: none;
  }

  summary::-webkit-details-marker {
    display: none;
  }

  summary :global(.icon) {
    color: var(--ink-3);
    transition: transform 0.15s var(--ease-out);
  }

  .cheat[open] summary :global(.icon) {
    transform: rotate(90deg);
  }

  summary:hover {
    color: var(--ink);
  }

  /* Never more than a third of the panel's height; the rest scrolls. */
  ul {
    list-style: none;
    margin: 0;
    padding: 0 6px 8px;
    max-height: 33vh;
    overflow-y: auto;
    overscroll-behavior: contain;
  }

  .row {
    display: flex;
    flex-direction: column;
    align-items: stretch;
    justify-content: flex-start;
    gap: 2px;
    width: 100%;
    height: auto;
    min-height: 0;
    padding: 6px;
    border: none;
    border-radius: var(--r-sm);
    background: transparent;
    box-shadow: none;
    text-align: left;
    font-weight: 400;
    line-height: 1.4;
    white-space: normal;
  }

  .row:hover {
    background: var(--chrome-hover);
  }

  /* Topic and command on one line; they wrap, never clip, when narrow. */
  .head {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    column-gap: 6px;
    min-width: 0;
  }

  .topic {
    font-size: var(--fs-sm);
    font-weight: 600;
    color: var(--accent);
  }

  .sep {
    color: var(--ink-3);
  }

  .cmd {
    padding: 0;
    background: none;
    font-family: var(--font-mono);
    font-size: var(--fs-xs);
    color: var(--ink-2);
    overflow-wrap: anywhere;
  }

  .ask {
    min-width: 0;
    font-size: var(--fs-sm);
    color: var(--ink-3);
    overflow-wrap: anywhere;
  }

  .done {
    display: inline-flex;
    align-items: center;
    gap: 3px;
    color: var(--ok);
  }
</style>
