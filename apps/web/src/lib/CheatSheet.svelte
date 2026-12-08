<script lang="ts">
  // What to ask a room's agent, at the bottom of the session's side panel.
  // A click copies the request, ready to paste into the agent. Agents
  // already know the commands from their instructions and managed skills.
  import Icon from './Icon.svelte';

  const KEY = 'atreon.cheatsheet.open';
  const items: { topic: string; ask: string; command: string }[] = [
    { topic: 'Plan', ask: 'Update the room plan with what you did', command: 'atreon plan' },
    { topic: 'Next steps', ask: 'Leave the next steps in the plan before you stop', command: 'atreon plan next' },
    { topic: 'Findings', ask: 'Record this as a finding', command: 'atreon finding' },
    { topic: 'Azure DevOps', ask: 'Read the linked work item', command: 'atreon azure' },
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
          <span class="topic">{item.topic}</span>
          <span class="ask">“{item.ask}”</span>
          <span class="cmd">
            {#if copied === item.ask}
              <span class="done"><Icon name="check" size={12} /> Copied</span>
            {:else}
              {item.command}
            {/if}
          </span>
        </button>
      </li>
    {/each}
  </ul>
</details>

<style>
  /* Sized by the panel, not the window: the panel is resizable. */
  .cheat {
    flex-shrink: 0;
    min-width: 0;
    container-type: inline-size;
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
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    align-items: baseline;
    gap: 2px 8px;
    width: 100%;
    height: auto;
    padding: 6px;
    border: none;
    border-radius: var(--r-sm);
    background: transparent;
    box-shadow: none;
    text-align: left;
    font-weight: 400;
  }

  .row:hover {
    background: var(--chrome-hover);
  }

  .topic {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: var(--fs-sm);
    font-weight: 600;
    color: var(--accent);
  }

  .cmd {
    font-family: var(--font-mono);
    font-size: var(--fs-xs);
    color: var(--ink-3);
    white-space: nowrap;
  }

  .done {
    display: inline-flex;
    align-items: center;
    gap: 3px;
    color: var(--ok);
    font-family: var(--font-ui);
  }

  .ask {
    grid-column: 1 / -1;
    min-width: 0;
    font-size: var(--fs-sm);
    color: var(--ink-2);
    line-height: 1.4;
    overflow-wrap: anywhere;
  }

  /* A narrow panel: the command goes under the request, on its own line. */
  @container (max-width: 260px) {
    .row {
      grid-template-columns: minmax(0, 1fr);
    }

    .cmd {
      order: 3;
      white-space: normal;
      overflow-wrap: anywhere;
    }
  }
</style>
