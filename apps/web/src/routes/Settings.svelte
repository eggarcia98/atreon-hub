<script lang="ts">
  // Instance settings. They are saved on the server, so every browser and
  // the desktop app share them. The instance config file is never written:
  // a value here only overrides what the UI shows.
  import { onMount } from 'svelte';
  import { errorMessage, type Instance } from '../lib/api';
  import Icon from '../lib/Icon.svelte';
  import { go } from '../lib/router.svelte';
  import { loadSettings, saveSettings, sessionSound, setSessionSound, settings } from '../lib/settings.svelte';

  let { instance }: { instance: Instance } = $props();

  let docsInput = $state('');
  let busy = $state(false);
  let error = $state('');
  let notice = $state('');

  const current = $derived(settings.value);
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
    dl {
      grid-template-columns: minmax(0, 1fr);
      gap: 2px;
    }

    dd + dt {
      margin-top: 8px;
    }
  }
</style>
