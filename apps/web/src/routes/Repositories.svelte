<script lang="ts">
  import { ask, confirmation } from '../lib/confirm.svelte';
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
      await load();
      if (editing === repo.id) await loadBranches(repo);
    } catch (e) {
      error = errorMessage(e);
    } finally {
      busy = false;
    }
  }

  let editing = $state<string | null>(null);
  const selectedRepo = $derived(repos.find((repo) => repo.id === editing));

  function cancelEdit() {
    if (busy || confirmation.pending) return;
    editing = null;
    error = notice = '';
  }

  let editId = $state('');
  let base = $state('');
  let githubUrl = $state<string | null>(null);
  let remoteBases = $state<string[]>([]);

  async function loadBranches(repo: Repository) {
    remoteBases = (await api.branches(repo.id))
      .filter((b) => b.remote)
      .map((b) => 'origin/' + b.name);
  }

  async function startEdit(repo: Repository) {
    editing = repo.id;
    editId = repo.id;
    base = repo.preferred_base ?? '';
    githubUrl = null;
    remoteBases = [];
    busy = true;
    error = notice = '';
    try {
      await loadBranches(repo);
    } catch (e) {
      error = errorMessage(e);
    } finally {
      busy = false;
    }
  }

  async function readGitHub(repo: Repository) {
    busy = true;
    error = notice = '';
    try {
      const preview = await api.githubRepository(repo.id);
      githubUrl = preview.url;
      editId = preview.id;
      base = preview.base ?? '';
    } catch (e) {
      error = errorMessage(e);
    } finally {
      busy = false;
    }
  }

  async function saveEdit(event: SubmitEvent, repo: Repository) {
    event.preventDefault();
    const nextId = editId.trim();
    if (nextId !== repo.id && !(await ask(
      `Rename ${repo.id} to ${nextId} and move its checkout and worktrees in all rooms and pre-rooms? Stop agents and consoles in these rooms first. Some agents may need a new session after the path changes.`,
      { confirmLabel: 'Rename repository' },
    ))) return;
    busy = true;
    error = notice = '';
    try {
      const updated = await api.editRepository(repo.id, nextId, base || null, githubUrl);
      editing = null;
      notice = `Saved ${updated.id}.`;
      await load();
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

<svelte:window onkeydown={(event) => editing && event.key === 'Escape' && !event.defaultPrevented && cancelEdit()} />

<div class="page" inert={!!selectedRepo}>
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

  {#if error && !editing}<p class="notice bad">{error}</p>{/if}
  {#if notice && !editing}<p class="notice"><Icon name="check-circle" size={15} />{notice}</p>{/if}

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
                      <button class="icon" disabled={busy} title="Edit {repo.id}" aria-label="Edit {repo.id}" onclick={() => startEdit(repo)}>
                        <Icon name="pencil" />
                      </button>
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

{#if selectedRepo}
  {@const repo = selectedRepo}
  <div class="backdrop" role="presentation" onclick={cancelEdit}></div>
  <div class="modal" role="dialog" aria-modal="true" aria-labelledby="edit-repo-title">
    <h2 id="edit-repo-title">Edit {repo.id}</h2>
    {#if error}<p class="error">{error}</p>{/if}
    {#if notice}<p class="notice">{notice}</p>{/if}
    <form onsubmit={(event) => saveEdit(event, repo)}>
      <div class="edit-fields">
        <label>
          Repository ID
          <input bind:value={editId} required maxlength="64" pattern="[a-z0-9]([a-z0-9-]*[a-z0-9])?" disabled={busy} />
        </label>
        <label>
          Base branch for new rooms
          <select bind:value={base} disabled={busy}>
            <option value="">Use origin/HEAD</option>
            {#if base && !remoteBases.includes(base)}
              <option value={base}>{base} (fetch first)</option>
            {/if}
            {#each remoteBases as branch}
              <option value={branch}>{branch}</option>
            {/each}
          </select>
        </label>
        <div class="actions">
          <button type="button" disabled={busy} onclick={() => fetchRepo(repo)}>Fetch branches</button>
          <button type="button" disabled={busy} onclick={() => readGitHub(repo)}>Read from GitHub</button>
        </div>
      </div>
      {#if githubUrl}
        <p class="hint">Saving will set origin to <code>{githubUrl}</code>.</p>
      {/if}
      <div class="modal-actions">
        <button class="primary" disabled={busy || !editId.trim() || (!!base && !remoteBases.includes(base))}>Save</button>
        <button type="button" disabled={busy} onclick={cancelEdit}>Cancel</button>
      </div>
    </form>
  </div>
{/if}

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

  .edit-fields {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 12px;
  }

  .edit-fields select,
  .edit-fields input {
    width: 100%;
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
