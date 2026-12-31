<script lang="ts">
  // Instance settings. They are saved on the server, so every browser and
  // the desktop app share them.
  import { onMount } from 'svelte';
  import { errorMessage, type Instance } from '../lib/api';
  import AgentIcon from '../lib/AgentIcon.svelte';
  import Icon from '../lib/Icon.svelte';
  import { go } from '../lib/router.svelte';
  import { loadSettings, saveSettings, sessionSound, setSessionSound, settings } from '../lib/settings.svelte';

  let { instance }: { instance: Instance } = $props();

  let docsInput = $state('');
  let busy = $state(false);
  let error = $state('');
  let notice = $state('');
  const tabs = [
    { key: 'agent_instructions', label: 'Claude Code & Codex', tools: ['claude-code', 'codex'] },
    { key: 'plan_skill', label: 'OpenCode', tools: ['opencode'] },
  ] as const;
  type Target = typeof tabs[number]['key'];
  let target = $state<Target>('agent_instructions');
  let editing = $state(false);
  const drafts = $state<Record<Target, string | null>>({ agent_instructions: null, plan_skill: null });
  const current = $derived(settings.value);
  const skill = $derived(target === 'plan_skill');
  const selected = $derived(skill ? tabs[1] : tabs[0]);

  function closeEditor(draft: string | null, saved = false) {
    drafts[target] = draft;
    editing = false;
    if (saved) notice = selected.label + ' instructions saved.';
  }

  function navigateTabs(event: KeyboardEvent) {
    if (event.key === 'Home') target = 'agent_instructions';
    else if (event.key === 'End') target = 'plan_skill';
    else if (event.key === 'ArrowLeft' || event.key === 'ArrowRight') {
      target = skill ? 'agent_instructions' : 'plan_skill';
    } else return;
    event.preventDefault();
    document.getElementById('tab-' + target)?.focus();
  }

  const defaultUrl = $derived(current?.docs_default_url ?? null);
  /** The URL the Room docs link redirects to: the saved one, else the default. */
  const docsLink = $derived(current?.docs_url ?? defaultUrl);
  const dirty = $derived(current !== null && docsInput.trim() !== (current.docs_url ?? ''));

  onMount(async () => {
    await loadSettings();
    docsInput = settings.value?.docs_url ?? '';
  });

  async function act(f: () => Promise<void>, done: string) {
    busy = true;
    error = '';
    notice = '';
    try {
      await f();
      notice = done;
    } catch (e) {
      error = errorMessage(e);
    } finally {
      busy = false;
    }
  }

  function saveDocs(event: SubmitEvent) {
    event.preventDefault();
    return act(async () => {
      await saveSettings({ docs_url: docsInput.trim() || null });
      docsInput = settings.value?.docs_url ?? '';
    }, 'Room docs link saved.');
  }

  function resetDocs() {
    return act(async () => {
      await saveSettings({ docs_url: null });
      docsInput = '';
    }, defaultUrl ? 'Room docs link reset to the default URL.' : 'Room docs link removed.');
  }

  function toggleSessions(event: Event) {
    const show = (event.currentTarget as HTMLInputElement).checked;
    return act(() => saveSettings({ show_sessions: show }), show ? 'Sessions are shown under rooms.' : 'Sessions are hidden under rooms.');
  }
</script>

<div class="page">
  <div class="page-head">
    <div>
      <h1>Settings</h1>
      <p>Instance settings are shared across browsers and the desktop app.</p>
    </div>
  </div>

  {#if error || settings.error}<p class="notice bad">{error || settings.error}</p>{/if}
  {#if notice}<p class="notice"><Icon name="check-circle" size={15} />{notice}</p>{/if}

  {#if current}
    <section class="panel" aria-labelledby="instruction-title">
      <div class="panel-head">
        <h2 id="instruction-title">Atreon instructions</h2>
        <span class="badge" class:ok={!!current[target]}>{current[target] ? 'Custom' : 'Default'}</span>
      </div>
      <div class="tabs" role="tablist" aria-label="Instruction source">
        {#each tabs as tab}
          <button
            type="button"
            role="tab"
            id={'tab-' + tab.key}
            aria-controls="instruction-panel"
            aria-selected={target === tab.key}
            tabindex={target === tab.key ? 0 : -1}
            onclick={() => target = tab.key}
            onkeydown={navigateTabs}
          >
            <span class="logos" aria-hidden="true">
              {#each tab.tools as tool}<AgentIcon {tool} size={15} />{/each}
            </span>
            {tab.label}
            {#if drafts[tab.key] !== null}<span class="dot" aria-label="Unsaved changes"></span>{/if}
          </button>
        {/each}
      </div>
      <div class="panel-body" role="tabpanel" id="instruction-panel" aria-labelledby={'tab-' + target}>
        <p class="hint">
          {#if skill}
            OpenCode uses the <code>atreon-plan</code> skill across all rooms.
            Claude Code and Codex can also read it, even with Atreon instructions turned off.
          {:else}
            Sent when you start or resume a room session with <em>Atreon instructions</em> checked.
            Pre-rooms use separate instructions.
          {/if}
        </p>
        <button disabled={busy} onclick={() => { editing = true; notice = ''; }}>
          <Icon name="pencil" size={15} />{drafts[target] === null ? 'Edit instructions' : 'Resume editing'}
        </button>
        {#if drafts[target] !== null}<span class="draft">Unsaved draft</span>{/if}
      </div>
    </section>
    {#if editing}
      {#await import('../lib/InstructionEditor.svelte')}
        <p class="muted" role="status">Opening editor…</p>
      {:then module}
        <module.default {target} title={selected.label} tools={selected.tools} saved={current[target]}
          baseline={skill ? current.default_plan_skill : current.default_instructions}
          limit={current.max_instruction_bytes} draft={drafts[target]} onclose={closeEditor} />
      {:catch e}
        <p class="notice bad">{errorMessage(e)}</p>
      {/await}
    {/if}

    <div class="panel">
      <div class="panel-head">
        <h2>Room docs link</h2>
        {#if current.docs_url}<span class="badge">Custom</span>{/if}
      </div>
      <div class="panel-body">
        <p class="hint">
          Target URL of the <em>Room docs</em> link, such as the public hostname of a reverse proxy or tunnel
          in front of the docs site. Leave empty to use the default URL.
        </p>
        <form class="form" onsubmit={saveDocs}>
          <label>
            URL
            <input
              type="url"
              inputmode="url"
              autocomplete="off"
              spellcheck="false"
              bind:value={docsInput}
              placeholder={defaultUrl ?? 'https://rooms.example.com'}
            />
          </label>
          <p class="hint">
            {#if defaultUrl}
              Default URL (<code>[docs]</code> in the instance config): <code>{defaultUrl}</code>
            {:else}
              No default URL: the docs site is disabled (no <code>[docs]</code> section in the instance config).
              The link is hidden until a URL is set here.
            {/if}
          </p>
          <div class="buttons">
            <button class="primary" disabled={busy || !dirty}>{busy ? 'Saving…' : 'Save'}</button>
            {#if current.docs_url}
              <button type="button" disabled={busy} onclick={resetDocs}>
                {defaultUrl ? 'Use default URL' : 'Remove'}
              </button>
            {/if}
          </div>
        </form>
      </div>
    </div>

    <div class="panel">
      <div class="panel-head"><h2>Left panel</h2></div>
      <div class="panel-body">
        <label class="check">
          <input type="checkbox" checked={current.show_sessions} disabled={busy} onchange={toggleSessions} />
          Show running sessions under each room
        </label>
        <p class="hint after">The list button next to <em>Rooms</em> changes the same setting.</p>
      </div>
    </div>
  {:else if !settings.error}
    <p class="muted">Loading…</p>
  {/if}

  <div class="panel">
    <div class="panel-head"><h2>Notifications</h2></div>
    <div class="panel-body">
      <label class="check">
        <input type="checkbox" checked={sessionSound.enabled}
          onchange={(event) => setSessionSound(event.currentTarget.checked)} />
        Play a sound when a session needs attention
      </label>
      <p class="hint after">Applies to every room. This preference is saved on this device.</p>
    </div>
  </div>

  <div class="panel">
    <div class="panel-head"><h2>This instance</h2></div>
    <div class="panel-body">
      <dl>
        <dt>Name</dt><dd>{instance.name}</dd>
        <dt>ID</dt><dd class="mono">{instance.id}</dd>
        <dt>Version</dt><dd>{instance.version}</dd>
        <dt>Connected at</dt><dd class="mono">{location.origin}</dd>
        <dt>Room docs link</dt>
        <dd>
          {#if docsLink}
            <span class="mono">{docsLink}</span>
          {:else}Off{/if}
        </dd>
      </dl>
      <div class="buttons">
        <button onclick={() => go('/updates')}><Icon name="download" size={14} />Check for updates</button>
      </div>
    </div>
  </div>
</div>

<style>
  .tabs {
    display: flex;
    border-bottom: 1px solid var(--line);
    padding: 0 8px;
  }

  .tabs button {
    position: relative;
    min-width: 0;
    height: auto;
    min-height: 42px;
    white-space: normal;
    padding: 6px 12px;
    margin-bottom: -1px;
    background: transparent;
    border: none;
    border-bottom: 2px solid transparent;
    border-radius: 0;
    box-shadow: none;
    color: var(--ink-3);
  }

  .tabs button:hover, .tabs button[aria-selected="true"] {
    color: var(--ink);
  }

  .tabs button[aria-selected="true"] {
    border-bottom-color: var(--accent);
  }

  .dot {
    position: absolute;
    right: 3px;
    top: 9px;
    height: 6px;
    width: 6px;
    border-radius: 50%;
    background: var(--accent);
  }

  .logos {
    display: inline-flex;
    align-items: center;
    gap: 5px;
  }

  #instruction-panel {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    padding-top: 16px;
    gap: 12px;
  }

  #instruction-panel .hint {
    flex: 1 1 340px;
    margin: 0;
    line-height: 1.55;
    color: var(--ink-2);
    font-size: var(--fs-base);
  }

  .draft {
    color: var(--warn);
    font-size: var(--fs-sm);
  }

  .hint {
    color: var(--ink-3);
    font-size: var(--fs-sm);
    margin: 0 0 12px;
  }

  .hint.after {
    margin: 8px 0 0;
  }

  .form {
    display: flex;
    flex-direction: column;
    gap: 8px;
    max-width: 640px;
  }

  .form .hint {
    margin: 0;
  }

  .buttons {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }

  dl {
    display: grid;
    grid-template-columns: max-content minmax(0, 1fr);
    gap: 6px 16px;
    margin: 0 0 14px;
  }

  dt {
    color: var(--ink-3);
  }

  dd {
    margin: 0;
    overflow-wrap: anywhere;
  }

  :global(html.phone) {
    .tabs button {
      padding-inline: 8px;
      font-size: var(--fs-sm);
    }

    #instruction-panel button {
      flex: 1 0 auto;
    }

    dl {
      grid-template-columns: minmax(0, 1fr);
      gap: 2px;
    }

    dd + dt {
      margin-top: 8px;
    }
  }
</style>
