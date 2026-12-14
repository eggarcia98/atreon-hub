<script lang="ts">
  import { ask } from '../lib/confirm.svelte';
  import { onMount } from 'svelte';
  import { api, deriveRepoId, errorMessage, type Repository } from '../lib/api';
  import Icon from '../lib/Icon.svelte';
  import StateBadge from '../lib/StateBadge.svelte';

  let repos = $state<Repository[]>([]);
  let error = $state('');
  let busy = $state(false);
  let notice = $state('');

  let id = $state('');
  let url = $state('');
  let frontend = $state(false);
  let adding = $state(false);

  const derivedId = $derived(deriveRepoId(url));

  let loaded = $state(false);

  async function load() {
    try {
      repos = await api.repositories();
    } catch (e) {
      error = errorMessage(e);
    } finally {
      loaded = true;
    }
  }

  async function clone(event: SubmitEvent) {
    event.preventDefault();
    busy = true;
    error = '';
    notice = '';
    try {
      const repo = await api.cloneRepository(id.trim(), url.trim(), frontend);
      notice = `Cloned ${repo.id}.`;
      id = '';
      url = '';
      frontend = false;
      adding = false;
    } catch (e) {
      error = errorMessage(e);
    } finally {
      busy = false;
      await load();
    }
  }

  async function fetchRepo(repo: Repository) {
    busy = true;
    error = '';
    notice = '';
    try {
      await api.fetchRepository(repo.id);
      notice = `Fetched ${repo.id}.`;
    } catch (e) {
      error = errorMessage(e);
    } finally {
      busy = false;
    }
  }

  // The failed repository being retried, and the URL to retry with.
  let retrying = $state<string | null>(null);
  let retryUrl = $state('');

  function startRetry(repo: Repository) {
    retrying = repo.id;
    retryUrl = repo.remote_url;
  }

  async function retry(repo: Repository) {
    busy = true;
    error = '';
    notice = '';
    try {
      await api.retryClone(repo.id, retryUrl.trim());
      notice = `Cloned ${repo.id}.`;
      retrying = null;
    } catch (e) {
      error = errorMessage(e);
    } finally {
      busy = false;
      await load();
    }
  }

  async function remove(repo: Repository) {
    const what =
      repo.state === 'ready'
        ? `This deletes its base checkout (repositories/${repo.id}) on the server.`
        : 'This also deletes anything the failed clone left on the server.';
    const ok = await ask(
      `Remove ${repo.id} from the catalog? ${what} Rooms that use it block the removal.`,
      { confirmLabel: 'Remove', danger: true },
    );
    if (!ok) return;
    busy = true;
    error = '';
    notice = '';
    try {
      await api.removeRepository(repo.id);
      notice = `Removed ${repo.id}.`;
    } catch (e) {
      error = errorMessage(e);
    } finally {
      busy = false;
      await load();
    }
  }

  onMount(load);
</script>

<div class="page">
  <div class="page-head">
    <div>
      <h1>Repositories</h1>
      <p>Base checkouts on the server. Rooms create their worktrees from these; fetching never changes them.</p>
    </div>
    <div class="actions">
      {#if !adding}
        <button class="primary" onclick={() => (adding = true)}><Icon name="plus" size={14} />Add repository</button>
      {/if}
    </div>
  </div>

  {#if error}<p class="notice bad">{error}</p>{/if}
  {#if notice}<p class="notice"><Icon name="check-circle" size={15} />{notice}</p>{/if}

  {#if adding || (loaded && repos.length === 0)}
    <form class="panel clone" onsubmit={clone}>
      <div class="panel-head">
        <h2>Clone a repository</h2>
        {#if repos.length > 0}
          <button type="button" class="icon" aria-label="Cancel" onclick={() => (adding = false)}><Icon name="x" /></button>
        {/if}
      </div>
      <div class="panel-body">
        <div class="fields">
          <label class="url">
            Remote URL
            <!-- svelte-ignore a11y_autofocus -->
            <input bind:value={url} placeholder="git@github.com:org/frontend.git" required autofocus />
          </label>
          <label>
            ID
            <input
              bind:value={id}
              placeholder={derivedId || 'From the URL'}
              pattern="[a-z0-9]([a-z0-9-]*[a-z0-9])?"
              maxlength="64"
            />
          </label>
          <button class="primary" disabled={busy || !url.trim()}>{busy ? 'Cloning…' : 'Clone'}</button>
        </div>
        <label class="check">
          <input type="checkbox" bind:checked={frontend} />
          Frontend repository: preferred as the agent's starting worktree
        </label>
        <p class="hint">
          {#if id.trim() || derivedId}Cloned as <code>{id.trim() || derivedId}</code>.{/if}
          The server clones as its own Linux user, with that user's Git credentials.
        </p>
      </div>
    </form>
  {/if}

  {#if repos.length > 0}
    <div class="panel">
      <!-- svelte-ignore a11y_no_noninteractive_tabindex (keyboard scrolling) -->
      <div class="table-scroll" role="region" aria-label="Repositories table" tabindex="0">
        <table class="stack">
          <thead><tr><th>Repository</th><th>Remote</th><th>Default branch</th><th>State</th><th></th></tr></thead>
          <tbody>
            {#each repos as repo (repo.id)}
              <tr>
                <td class="name">
                  <strong>{repo.id}</strong>
                  {#if repo.is_frontend}<span class="badge">Frontend</span>{/if}
                </td>
                <td class="mono remote full" title={repo.remote_url}>{repo.remote_url}</td>
                <td class="mono">{repo.default_base ?? ''}</td>
                <td>
                  <StateBadge state={repo.state} />
                  {#if repo.last_error}<div class="error small">{repo.last_error}</div>{/if}
                </td>
                <td class="end">
                  <div class="repo-actions">
                    {#if repo.state === 'ready'}
                      <button class="icon" disabled={busy} title="Fetch from origin" aria-label="Fetch {repo.id}" onclick={() => fetchRepo(repo)}>
                        <Icon name="download" />
                      </button>
                    {:else if repo.state === 'clone_failed'}
                      <button class="small" disabled={busy} onclick={() => startRetry(repo)}>Retry…</button>
                    {/if}
                    {#if repo.state !== 'cloning'}
                      <button class="icon danger" disabled={busy} title="Remove from the catalog" aria-label="Remove {repo.id}" onclick={() => remove(repo)}>
                        <Icon name="trash" />
                      </button>
                    {/if}
                  </div>
                </td>
              </tr>
              {#if retrying === repo.id}
                <tr>
                  <td colspan="5" class="full">
                    <div class="fields">
                      <label class="url">
                        Remote URL, or another address for it (for example SSH)
                        <input bind:value={retryUrl} required />
                      </label>
                      <button class="primary" disabled={busy || !retryUrl.trim()} onclick={() => retry(repo)}>
                        {busy ? 'Cloning…' : 'Clone again'}
                      </button>
                      <button disabled={busy} onclick={() => (retrying = null)}>Cancel</button>
                    </div>
                  </td>
                </tr>
              {/if}
            {/each}
          </tbody>
        </table>
      </div>
    </div>
  {/if}
</div>

<style>
  .fields {
    display: flex;
    gap: 10px;
    align-items: flex-end;
    flex-wrap: wrap;
  }

  .url {
    flex: 1;
    min-width: min(280px, 100%);
  }

  .clone label.check {
    margin-top: 12px;
  }

  .hint {
    margin-top: 8px;
    color: var(--ink-3);
    font-size: var(--fs-sm);
  }

  td {
    vertical-align: middle;
  }

  .name .badge {
    margin-left: 6px;
  }

  .remote {
    color: var(--ink-2);
    max-width: 320px;
  }

  .repo-actions {
    display: flex;
    flex-wrap: wrap;
    gap: 2px;
    justify-content: flex-end;
    padding-top: 5px;
    padding-bottom: 5px;
  }
</style>
