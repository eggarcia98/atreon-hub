<script lang="ts">
  import { onMount } from 'svelte';
  import { api, errorMessage, type Repository, type Task } from '../lib/api';
  import { go } from '../lib/router.svelte';
  import StateBadge from '../lib/StateBadge.svelte';

  let tasks = $state<Task[]>([]);
  let repos = $state<Repository[]>([]);
  let error = $state('');
  let busy = $state(false);

  let title = $state('');
  let members = $state<{ repo_id: string; base_ref: string }[]>([]);

  const readyRepos = $derived(repos.filter((r) => r.state === 'ready'));

  async function load() {
    try {
      [tasks, repos] = await Promise.all([api.tasks(), api.repositories()]);
      if (members.length === 0 && readyRepos.length > 0) addMember();
    } catch (e) {
      error = errorMessage(e);
    }
  }

  function addMember() {
    const used = new Set(members.map((m) => m.repo_id));
    const next = readyRepos.find((r) => !used.has(r.id));
    if (next) members.push({ repo_id: next.id, base_ref: next.default_base ?? '' });
  }

  // Switching the repository resets the base to its default branch.
  function selectRepo(member: { repo_id: string; base_ref: string }) {
    member.base_ref = repos.find((r) => r.id === member.repo_id)?.default_base ?? '';
  }

  async function create(event: SubmitEvent) {
    event.preventDefault();
    busy = true;
    error = '';
    try {
      const task = await api.createTask(title.trim(), members);
      go(`/tasks/${task.id}`);
    } catch (e) {
      error = errorMessage(e);
      await load();
    } finally {
      busy = false;
    }
  }

  onMount(load);
</script>

<h1>Tasks</h1>

<form class="card" onsubmit={create}>
  <h2>New task</h2>
  {#if readyRepos.length === 0}
    <p class="muted">Clone a repository first, under <a href="#/repositories">Repositories</a>.</p>
  {:else}
    <label>
      Title
      <input bind:value={title} placeholder="Fix login redirect" maxlength="200" required />
    </label>
    {#each members as member, i (i)}
      <div class="row member">
        <label>
          Repository
          <select bind:value={member.repo_id} onchange={() => selectRepo(member)}>
            {#each readyRepos as repo (repo.id)}
              <option value={repo.id}>{repo.id}</option>
            {/each}
          </select>
        </label>
        <label>
          Base ref
          <input bind:value={member.base_ref} placeholder="origin/main" required />
        </label>
        <button type="button" disabled={members.length === 1} onclick={() => members.splice(i, 1)}>
          Remove
        </button>
      </div>
    {/each}
    <div class="row actions">
      <button type="button" disabled={members.length >= readyRepos.length} onclick={addMember}>
        Add repository
      </button>
      <button class="primary" disabled={busy || !title.trim()}>
        {busy ? 'Creating worktrees…' : 'Create task'}
      </button>
    </div>
  {/if}
</form>

{#if error}<p class="error">{error}</p>{/if}

<div class="card">
  {#if tasks.length === 0}
    <p class="muted">No tasks yet.</p>
  {:else}
    <table>
      <thead><tr><th>#</th><th>Title</th><th>State</th><th>Repositories</th><th></th></tr></thead>
      <tbody>
        {#each tasks as task (task.id)}
          <tr>
            <td>{task.id}</td>
            <td><a href="#/tasks/{task.id}">{task.title}</a></td>
            <td><StateBadge state={task.state} /></td>
            <td>{task.members.map((m) => m.repo_id).join(', ')}</td>
            <td>
              {#if task.active_run}
                <a href="#/runs/{task.active_run}">Agent running</a>
              {/if}
            </td>
          </tr>
        {/each}
      </tbody>
    </table>
  {/if}
</div>

<style>
  form {
    display: flex;
    flex-direction: column;
    gap: 12px;
  }

  .actions {
    justify-content: space-between;
  }
</style>
