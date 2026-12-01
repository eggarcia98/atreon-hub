<script lang="ts">
  import { onMount } from 'svelte';
  import { api, deriveRepoId, errorMessage, type Repository } from '../lib/api';
  import StateBadge from '../lib/StateBadge.svelte';

  let repos = $state<Repository[]>([]);
  let error = $state('');
  let busy = $state(false);
  let notice = $state('');

  let id = $state('');
  let url = $state('');
  let frontend = $state(false);

  const derivedId = $derived(deriveRepoId(url));

  async function load() {
    try {
      repos = await api.repositories();
    } catch (e) {
      error = errorMessage(e);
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
    if (!confirm(`Remove ${repo.id} from the catalog? ${what} Tasks that use it block the removal.`))
      return;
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

<h1>Repositories</h1>

<form class="card" onsubmit={clone}>
  <h2>Clone a repository</h2>
  <div class="row">
    <label class="grow">
      Remote URL
      <input bind:value={url} placeholder="git@github.com:org/frontend.git" required />
    </label>
    <label>
      ID (optional)
      <input
        bind:value={id}
        placeholder={derivedId || 'from the URL'}
        pattern="[a-z0-9]([a-z0-9-]*[a-z0-9])?"
        maxlength="64"
      />
    </label>
    <label class="check">
      <span><input type="checkbox" bind:checked={frontend} /> Frontend</span>
    </label>
    <button class="primary" disabled={busy}>{busy ? 'Working…' : 'Clone'}</button>
  </div>
  <p class="muted">
    {#if id.trim()}
      Will be cloned as <code>{id.trim()}</code>.
    {:else if derivedId}
      Will be cloned as <code>{derivedId}</code> (from the URL). Set an ID to use another name.
    {:else}
      The ID defaults to the repository name in the URL.
    {/if}
    The server clones as its own Linux user, with that user's Git credentials.
  </p>
</form>

{#if error}<p class="error">{error}</p>{/if}
{#if notice}<p class="muted">{notice}</p>{/if}

<div class="card">
  {#if repos.length === 0}
    <p class="muted">No repositories yet.</p>
  {:else}
    <table>
      <thead><tr><th>ID</th><th>State</th><th>Remote</th><th></th></tr></thead>
      <tbody>
        {#each repos as repo (repo.id)}
          <tr>
            <td>
              <strong>{repo.id}</strong>
              {#if repo.is_frontend}<span class="badge">frontend</span>{/if}
            </td>
            <td>
              <StateBadge state={repo.state} />
              {#if repo.last_error}<div class="error">{repo.last_error}</div>{/if}
            </td>
            <td class="mono">{repo.remote_url}</td>
            <td class="actions">
              {#if repo.state === 'ready'}
                <button disabled={busy} onclick={() => fetchRepo(repo)}>Fetch</button>
              {:else if repo.state === 'clone_failed'}
                <button disabled={busy} onclick={() => startRetry(repo)}>Retry…</button>
              {/if}
              {#if repo.state !== 'cloning'}
                <button class="danger" disabled={busy} onclick={() => remove(repo)}>Remove</button>
              {/if}
            </td>
          </tr>
          {#if retrying === repo.id}
            <tr>
              <td colspan="4">
                <div class="row">
                  <label class="grow">
                    Remote URL (change it to clone from another address, for example SSH)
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
  {/if}
</div>

<style>
  .grow {
    flex: 1;
    min-width: 260px;
  }

  .actions {
    display: flex;
    gap: 6px;
    justify-content: flex-end;
  }

  .check span {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 6px 0;
    color: var(--text);
  }
</style>
