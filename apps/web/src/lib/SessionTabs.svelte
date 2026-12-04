<script lang="ts">
  // Open sessions as tabs across the top of the workspace. Closing a tab
  // only hides it here; the agent keeps running on the server.
  import AgentIcon from './AgentIcon.svelte';
  import { data, refreshRun, taskById } from './data.svelte';
  import Icon from './Icon.svelte';
  import { closeTab, openSession, ui } from './router.svelte';

  $effect(() => {
    for (const id of ui.tabs) if (!data.runs[id]) void refreshRun(id);
  });

  function label(id: string): string {
    const run = data.runs[id];
    const task = taskById(run?.task_id);
    const name = task?.title ?? (run ? `Task ${run.task_id}` : 'Session');
    return run?.console ? `${name} · console` : name;
  }

  const live = (id: string) => {
    const s = data.runs[id]?.state;
    return s === 'running' || s === 'starting';
  };

  function onkey(event: KeyboardEvent, id: string) {
    if (event.key === 'Delete' || (event.key === 'w' && (event.ctrlKey || event.metaKey))) {
      event.preventDefault();
      closeTab(id);
    }
  }
</script>

{#if ui.tabs.length}
  <div class="tabs" role="tablist" aria-label="Open sessions">
    {#each ui.tabs as id (id)}
      {@const run = data.runs[id]}
      {@const active = ui.view.kind === 'session' && ui.view.run === id}
      <div class="tab" class:active class:ended={run && !live(id)}>
        <button
          class="open"
          role="tab"
          aria-selected={active}
          title={label(id)}
          onclick={() => openSession(id)}
          onkeydown={(e) => onkey(e, id)}
        >
          {#if run?.tool && !run.console}
            <AgentIcon tool={run.tool} size={14} dim={!live(id)} />
          {:else}
            <Icon name="terminal" size={14} />
          {/if}
          <span class="name">{label(id)}</span>
          {#if live(id)}
            {@const review = data.activity[id] === 'waiting'}
            <span class="dot" class:review aria-label={review ? 'Needs review' : 'Running'} title={review ? 'Needs review' : undefined}></span>
          {/if}
        </button>
        <button class="close" title="Close tab (the session keeps running)" aria-label="Close tab" onclick={() => closeTab(id)}>
          <Icon name="x" size={13} />
        </button>
      </div>
    {/each}
  </div>
{/if}

<style>
  .tabs {
    display: flex;
    align-items: flex-end;
    gap: 2px;
    height: 40px;
    padding: 0 10px;
    background: var(--chrome);
    border-bottom: 1px solid var(--line);
    overflow-x: auto;
    flex-shrink: 0;
    scrollbar-width: none;
  }

  .tab {
    display: flex;
    align-items: center;
    height: 32px;
    max-width: 240px;
    min-width: 120px;
    border: 1px solid transparent;
    border-bottom: none;
    border-radius: var(--r-md) var(--r-md) 0 0;
    color: var(--ink-2);
    position: relative;
    top: 1px;
  }

  .tab:hover {
    background: var(--chrome-hover);
  }

  .tab.active {
    background: var(--canvas);
    border-color: var(--line);
    color: var(--ink);
  }

  .tab.ended .name {
    color: var(--ink-3);
  }

  .open {
    flex: 1;
    min-width: 0;
    justify-content: flex-start;
    gap: 8px;
    height: 30px;
    padding: 0 4px 0 10px;
    border: none;
    background: transparent;
    box-shadow: none;
    font-weight: 450;
    color: inherit;
  }

  .open:hover {
    background: transparent;
  }

  .name {
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--accent);
    flex-shrink: 0;
  }

  .dot.review {
    width: 7px;
    height: 7px;
    background: var(--warn-dot);
  }

  .close {
    width: 22px;
    height: 22px;
    padding: 0;
    margin-right: 5px;
    border: none;
    background: transparent;
    box-shadow: none;
    color: var(--ink-3);
    opacity: 0;
  }

  .tab:hover .close,
  .tab.active .close,
  .close:focus-visible {
    opacity: 1;
  }

  .close:hover {
    background: var(--chrome-hover);
    color: var(--ink);
  }
</style>
