<script lang="ts">
  // Help at the bottom of the session's side panel, in two tabs: what to ask a
  // room's agent, and the main scripts of the room's repositories as agents
  // recorded them. A click copies the request or the command. Agents already
  // know the atreon commands from their instructions and managed skills.
  import { api, errorMessage, isConnectionError, type RepoScripts } from './api';
  import { ago } from './data.svelte';
  import { engineLogo } from './engineLogos';
  import Icon from './Icon.svelte';

  let { room }: { room: number } = $props();

  const OPEN_KEY = 'atreon.cheatsheet.open';
  const TAB_KEY = 'atreon.cheatsheet.tab';
  const TABS = [
    ['ask', 'Ask the agent'],
    ['scripts', 'Scripts'],
  ] as const;
  type Tab = (typeof TABS)[number][0];

  const items: { topic: string; ask: string; command: string }[] = [
    { topic: 'Plan', ask: 'Update the plan', command: 'atreon plan' },
    { topic: 'Next steps', ask: 'Leave the next steps', command: 'atreon plan next' },
    { topic: 'Finding', ask: 'Record this as a finding', command: 'atreon finding' },
    { topic: 'Azure', ask: 'Read the work item', command: 'atreon azure' },
    { topic: 'Scripts', ask: 'Run atreon scripts status', command: 'atreon scripts' },
  ];

  let open = $state(localStorage.getItem(OPEN_KEY) !== 'false');
  let tab = $state<Tab>(localStorage.getItem(TAB_KEY) === 'scripts' ? 'scripts' : 'ask');
  let copied = $state<string | null>(null);
  // Kept with their room, so another room never shows them.
  let loaded = $state<{ room: number; repos: RepoScripts[] } | null>(null);
  let failed = $state<{ room: number; message: string } | null>(null);
  const repos = $derived(loaded?.room === room ? loaded.repos : null);
  const error = $derived(failed?.room === room ? failed.message : '');

  function remember(key: string, value: string) {
    try {
      localStorage.setItem(key, value);
    } catch {
      // Kept until reload.
    }
  }

  function toggle() {
    open = !open;
    remember(OPEN_KEY, String(open));
  }

  function select(next: Tab) {
    tab = next;
    remember(TAB_KEY, next);
    if (!open) toggle();
  }

  function onkey(e: KeyboardEvent) {
    const at = TABS.findIndex(([key]) => key === tab);
    const to =
      e.key === 'ArrowRight'
        ? (at + 1) % TABS.length
        : e.key === 'ArrowLeft'
          ? (at + TABS.length - 1) % TABS.length
          : e.key === 'Home'
            ? 0
            : e.key === 'End'
              ? TABS.length - 1
              : -1;
    if (to < 0) return;
    e.preventDefault();
    select(TABS[to][0]);
    document.getElementById(`cheat-tab-${TABS[to][0]}`)?.focus();
  }

  async function refresh(id: number) {
    try {
      const got = await api.scripts(id);
      if (id !== room) return;
      loaded = { room: id, repos: got };
      failed = null;
    } catch (e) {
      if (id === room && !isConnectionError(e)) failed = { room: id, message: errorMessage(e) };
    }
  }

  $effect(() => {
    const id = room;
    if (!open || tab !== 'scripts') return;
    void refresh(id);
    const timer = setInterval(() => {
      if (document.visibilityState === 'visible') void refresh(id);
    }, 5000);
    return () => clearInterval(timer);
  });

  async function copy(key: string, text: string) {
    try {
      await navigator.clipboard.writeText(text);
      copied = key;
      setTimeout(() => (copied = copied === key ? null : copied), 1500);
    } catch {
      // The browser refused; the text stays visible to copy by hand.
    }
  }
</script>

<section class="cheat" class:open>
  <header>
    <button
      class="toggle icon"
      aria-expanded={open}
      aria-controls="cheat-body"
      aria-label={open ? 'Collapse help' : 'Expand help'}
      onclick={toggle}
    >
      <Icon name="chevron-right" size={12} />
    </button>
    <div class="tabs" role="tablist" aria-label="Help">
      {#each TABS as [key, name] (key)}
        <button
          class="tab"
          role="tab"
          id="cheat-tab-{key}"
          aria-selected={tab === key}
          aria-controls="cheat-panel-{key}"
          tabindex={tab === key ? 0 : -1}
          onclick={() => select(key)}
          onkeydown={onkey}
        >
          {name}
        </button>
      {/each}
    </div>
    <span class="announce" aria-live="polite">{copied ? 'Copied' : ''}</span>
  </header>

  <div id="cheat-body" class="body" hidden={!open}>
    <div id="cheat-panel-ask" role="tabpanel" aria-labelledby="cheat-tab-ask" hidden={tab !== 'ask'}>
      <ul>
        {#each items as item (item.topic)}
          <li>
            <button class="row" title="Copy the request" onclick={() => copy(item.ask, item.ask)}>
              <span class="head">
                <span class="topic">{item.topic}</span>
                <span class="sep" aria-hidden="true">–</span>
                <code class="cmd">{item.command}</code>
              </span>
              <span class="note">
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
    </div>

    <div id="cheat-panel-scripts" role="tabpanel" aria-labelledby="cheat-tab-scripts" hidden={tab !== 'scripts'}>
      {#if error}<p class="problem">{error}</p>{/if}
      {#each repos ?? [] as repo (repo.repository)}
        <div class="repo">
          <span class="name">{repo.repository}</span>
          {#if repo.updated_at}<span class="when">{ago(repo.updated_at)}</span>{/if}
        </div>
        {#if repo.error}
          <p class="problem">{repo.error}</p>
        {:else if !repo.updated_at}
          <p class="empty">No scripts yet. An agent records them when it starts work in a room.</p>
        {:else if repo.scripts.length === 0}
          <p class="empty">This repository has no scripts to run.</p>
        {:else}
          <ul>
            {#each repo.scripts as script (script.command)}
              {@const key = `${repo.repository}\n${script.command}`}
              {@const logo = engineLogo(script.engine)}
              <li>
                <button class="row script" title="Copy the command" onclick={() => copy(key, script.command)}>
                  <span class="text">
                    <code class="cmd run">{script.command}</code>
                    <span class="note">
                      {#if copied === key}
                        <span class="done"><Icon name="check" size={12} /> Copied</span>
                      {:else}
                        {script.description}
                      {/if}
                    </span>
                  </span>
                  {#if logo}
                    <span class="logo" role="img" title={logo.label} aria-label={logo.label}>
                      <svg viewBox="0 0 24 24" width="18" height="18" aria-hidden="true">
                        <path d={logo.path} fill="currentColor" />
                      </svg>
                    </span>
                  {:else}
                    <span class="engine">{script.engine}</span>
                  {/if}
                </button>
              </li>
            {/each}
          </ul>
        {/if}
      {:else}
        {#if !error}<p class="empty">{repos ? 'This room has no repositories.' : 'Loading…'}</p>{/if}
      {/each}
    </div>
  </div>
</section>

<style>
  .cheat {
    flex-shrink: 0;
    min-width: 0;
    border-top: 1px solid var(--line);
    background: var(--sunken);
  }

  header {
    display: flex;
    align-items: stretch;
    gap: 2px;
    min-height: 32px;
    padding: 0 6px;
  }

  .toggle,
  .tab {
    height: auto;
    min-height: 0;
    border: none;
    border-radius: var(--r-sm);
    background: transparent;
    box-shadow: none;
  }

  .toggle {
    justify-content: center;
    width: 24px;
    padding: 0;
    color: var(--ink-3);
  }

  .toggle :global(.icon) {
    transition: transform 0.15s var(--ease-out);
  }

  .open .toggle :global(.icon) {
    transform: rotate(90deg);
  }

  .tabs {
    display: flex;
    flex-wrap: wrap;
    align-items: stretch;
    gap: 2px;
    min-width: 0;
  }

  .tab {
    padding: 0 6px;
    border-bottom: 2px solid transparent;
    border-radius: 0;
    font-size: var(--fs-sm);
    font-weight: 600;
    color: var(--ink-3);
  }

  .tab[aria-selected='true'] {
    border-bottom-color: var(--accent);
    color: var(--ink);
  }

  .toggle:hover,
  .tab:hover {
    background: var(--chrome-hover);
    color: var(--ink);
  }

  .announce {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip-path: inset(50%);
    white-space: nowrap;
  }

  /* Never more than a third of the panel's height; the rest scrolls. */
  .body {
    padding: 0 6px 8px;
    max-height: 33vh;
    overflow-y: auto;
    overscroll-behavior: contain;
  }

  ul {
    list-style: none;
    margin: 0;
    padding: 0;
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

  /* On one line; they wrap, never clip, when narrow. */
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
    min-width: 0;
    padding: 0;
    background: none;
    font-family: var(--font-mono);
    font-size: var(--fs-xs);
    color: var(--ink-2);
    overflow-wrap: anywhere;
  }

  .cmd.run {
    color: var(--ink);
  }

  /* The engine sits at the right edge, centered on both lines. */
  .script {
    flex-direction: row;
    align-items: center;
    gap: 8px;
  }

  .text {
    display: flex;
    flex: 1;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }

  .logo {
    display: inline-flex;
    flex-shrink: 0;
    color: var(--ink-2);
  }

  .engine {
    flex-shrink: 0;
    max-width: 40%;
    overflow-wrap: anywhere;
    padding: 0 5px;
    border: 1px solid var(--accent-line);
    border-radius: var(--r-sm);
    background: var(--accent-soft);
    font-size: var(--fs-xs);
    color: var(--ink-2);
  }

  .note {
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

  .repo {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    justify-content: space-between;
    column-gap: 8px;
    padding: 8px 6px 2px;
  }

  .name {
    min-width: 0;
    font-size: var(--fs-sm);
    font-weight: 600;
    color: var(--accent);
    overflow-wrap: anywhere;
  }

  .when {
    font-size: var(--fs-xs);
    color: var(--ink-3);
  }

  .empty,
  .problem {
    margin: 0;
    padding: 4px 6px;
    font-size: var(--fs-sm);
    color: var(--ink-3);
    overflow-wrap: anywhere;
  }

  .problem {
    color: var(--danger);
  }

  /* Touch: the global 44 px rule sets the header's height; keep the chevron
     as wide. */
  :global(html.phone) {
    .toggle {
      width: 44px;
    }
  }
</style>
