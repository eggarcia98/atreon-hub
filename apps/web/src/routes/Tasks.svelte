<script lang="ts">
  import { onMount } from 'svelte';
  import {
    api,
    defaultBranch,
    errorMessage,
    TASK_KINDS,
    type Repository,
    type Task,
    type TaskKind,
  } from '../lib/api';
  import { go } from '../lib/router.svelte';
  import StateBadge from '../lib/StateBadge.svelte';

  let tasks = $state<Task[]>([]);
  let repos = $state<Repository[]>([]);
  let error = $state('');
  let busy = $state(false);

  let title = $state('');
  let kind = $state<TaskKind>('feature');
  // A number input binds a number, or null when empty ("next in the sequence").
  let taskId = $state<number | null>(null);
  const chosenId = $derived(
    typeof taskId === 'number' && Number.isInteger(taskId) && taskId > 0 ? taskId : null,
  );
  // The branch follows the kind and title until the operator edits it.
  let branch = $state('');
  let branchEdited = $state(false);
  const generatedBranch = $derived(
    defaultBranch(kind, title, chosenId),
  );
  $effect(() => {
    if (!branchEdited) branch = generatedBranch;
  });

  const KIND_LABELS: Record<TaskKind, string> = {
    feature: 'Feature',
    bug: 'Bug',
    task: 'Task',
    hotfix: 'Hotfix',
  };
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
      const task = await api.createTask({
        title: title.trim(),
        kind,
        id: chosenId,
        branch: branchEdited ? branch.trim() || null : null,
        repositories: members,
      });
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
    <div class="row">
      <label class="id">
        ID (optional)
        <input bind:value={taskId} type="number" min="1" step="1" placeholder="next" />
      </label>
      <label class="grow">
        Task name
        <input bind:value={title} placeholder="Fix login redirect" maxlength="200" required />
      </label>
    </div>
    <fieldset class="kinds">
      <legend>Type</legend>
      {#each TASK_KINDS as k (k)}
        <label class="radio">
          <input type="radio" name="kind" value={k} bind:group={kind} />
          {KIND_LABELS[k]}
        </label>
      {/each}
    </fieldset>
    {#if kind === 'hotfix'}
      <p class="warn-text">
        ⚠ Hotfix: make sure each base ref below is the branch the fix must be applied to (for
        example the production branch), not the development branch.
      </p>
    {/if}
    <label>
      <span class="branch-label">
        Branch for this project
        {#if branchEdited}
          <button
            type="button"
            class="link"
            onclick={() => {
              branchEdited = false;
              branch = generatedBranch;
            }}>Reset</button
          >
        {/if}
      </span>
      <input
        class="mono"
        bind:value={branch}
        oninput={() => (branchEdited = branch !== generatedBranch)}
        maxlength="255"
        required
      />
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
      <thead>
        <tr><th>#</th><th>Title</th><th>Type</th><th>State</th><th>Repositories</th><th></th></tr>
      </thead>
      <tbody>
        {#each tasks as task (task.id)}
          <tr>
            <td>{task.id}</td>
            <td><a href="#/tasks/{task.id}">{task.title}</a></td>
            <td><span class="badge">{KIND_LABELS[task.kind]}</span></td>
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

  .id {
    width: 120px;
  }

  .grow {
    flex: 1;
    min-width: 220px;
  }

  .grow input {
    width: 100%;
  }

  .kinds {
    display: flex;
    gap: 16px;
    border: 1px solid var(--border);
    border-radius: 6px;
    padding: 6px 12px;
  }

  .kinds legend {
    color: var(--muted);
    font-size: 12.5px;
  }

  .radio {
    flex-direction: row;
    align-items: center;
    gap: 6px;
    color: var(--text);
    font-size: 14px;
  }

  .warn-text {
    color: var(--warn);
    margin: 0;
  }

  .branch-label {
    display: flex;
    gap: 8px;
  }

  button.link {
    border: none;
    background: none;
    padding: 0;
    color: var(--accent);
  }
</style>
