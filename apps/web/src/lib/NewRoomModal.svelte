<script lang="ts">
  // New room: a name, a type, the branch every worktree gets, and the
  // repositories with the ref each worktree starts from. A room can also
  // continue an existing branch: each worktree then checks it out as it is.
  import { onMount } from 'svelte';
  import {
    api,
    defaultBranch,
    errorMessage,
    ROOM_KINDS,
    type Repository,
    type RoomKind,
  } from './api';
  import { refreshRooms } from './data.svelte';
  import Icon from './Icon.svelte';
  import { go, openRoom } from './router.svelte';

  let { onclose }: { onclose: () => void } = $props();

  let repos = $state<Repository[]>([]);
  let loaded = $state(false);
  let error = $state('');
  let busy = $state(false);

  let title = $state('');
  let kind = $state<RoomKind>('feature');
  // A number input binds a number, or null when empty ("next in the sequence").
  let roomId = $state<number | null>(null);
  const chosenId = $derived(
    typeof roomId === 'number' && Number.isInteger(roomId) && roomId > 0 ? roomId : null,
  );
  // A new branch follows the type and name until the operator edits it.
  let existing = $state(false);
  let branch = $state('');
  let branchEdited = $state(false);
  let existingBranch = $state('');
  const generatedBranch = $derived(defaultBranch(kind, title, chosenId));
  $effect(() => {
    if (!branchEdited) branch = generatedBranch;
  });
  let step = $state('');

  const KIND_LABELS: Record<RoomKind, string> = {
    feature: 'Feature',
    bug: 'Bug',
    task: 'Task',
    hotfix: 'Hotfix',
  };
  let members = $state<{ repo_id: string; base_ref: string }[]>([]);
  const readyRepos = $derived(repos.filter((r) => r.state === 'ready'));

  async function load() {
    try {
      repos = await api.repositories();
      if (members.length === 0 && readyRepos.length > 0) addMember();
    } catch (e) {
      error = errorMessage(e);
    } finally {
      loaded = true;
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
      if (existing) {
        // The branch may be new on the remote: fetch first. A failed fetch
        // (offline remote) still lets a local branch be used.
        step = 'Fetching…';
        await Promise.allSettled(members.map((m) => api.fetchRepository(m.repo_id)));
      }
      step = 'Creating worktrees…';
      const room = await api.createRoom({
        title: title.trim(),
        kind,
        id: chosenId,
        branch: existing ? existingBranch.trim() : branchEdited ? branch.trim() || null : null,
        existing_branch: existing,
        repositories: existing ? members.map((m) => ({ repo_id: m.repo_id, base_ref: '' })) : members,
      });
      await refreshRooms();
      openRoom(room.id);
    } catch (e) {
      error = errorMessage(e);
      busy = false;
      await load();
    }
  }

  function onkey(event: KeyboardEvent) {
    if (event.key === 'Escape' && !busy) onclose();
  }

  onMount(load);
</script>

<svelte:window onkeydown={onkey} />

<div class="backdrop" role="presentation" onclick={() => !busy && onclose()}></div>
<div class="modal" role="dialog" aria-modal="true" aria-labelledby="new-room-title">
<form onsubmit={create}>
  <div class="head">
    <h2 id="new-room-title">New room</h2>
    <button type="button" class="icon" aria-label="Close" onclick={onclose}><Icon name="x" /></button>
  </div>

  {#if loaded && readyRepos.length === 0}
    <p class="muted">Clone a repository first; every room works on one or more of them.</p>
    <div class="modal-actions">
      <button type="button" onclick={onclose}>Cancel</button>
      <button
        type="button"
        class="primary"
        onclick={() => {
          onclose();
          go('/repositories');
        }}>Go to repositories</button
      >
    </div>
  {:else}
    <label>
      Name
      <!-- svelte-ignore a11y_autofocus -->
      <input bind:value={title} placeholder="Fix login redirect" maxlength="200" required autofocus />
    </label>

    <div class="pair">
      <fieldset>
        <legend>Type</legend>
        <div class="segmented" role="radiogroup">
          {#each ROOM_KINDS as k (k)}
            <label class:on={kind === k}>
              <input type="radio" name="kind" value={k} bind:group={kind} />
              {KIND_LABELS[k]}
            </label>
          {/each}
        </div>
      </fieldset>
      <label class="id">
        ID
        <input bind:value={roomId} type="number" min="1" step="1" placeholder="Next" />
      </label>
    </div>

    {#if kind === 'hotfix'}
      <p class="callout">
        <Icon name="alert" size={15} />
        Start each worktree from the branch the fix is for, usually the production branch, not the
        development branch.
      </p>
    {/if}

    <fieldset>
      <legend>Branch</legend>
      <div class="segmented" role="radiogroup">
        <label class:on={!existing}>
          <input type="radio" name="branch-mode" value={false} bind:group={existing} />
          New branch
        </label>
        <label class:on={existing}>
          <input type="radio" name="branch-mode" value={true} bind:group={existing} />
          Existing branch
        </label>
      </div>
    </fieldset>

    {#if existing}
    <label>
      Existing branch
      <input
        class="mono"
        bind:value={existingBranch}
        placeholder="feat/checkout-redesign"
        maxlength="255"
        required
      />
      <span class="hint">
        Each worktree checks it out as it is, or creates it from <code>origin/{existingBranch.trim() || '<branch>'}</code>
        when only the remote has it. The branch must not be checked out anywhere else.
      </span>
    </label>
    {:else}
    <label>
      <span class="label-row">
        New branch
        {#if branchEdited}
          <button
            type="button"
            class="link small"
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
    {/if}

    <fieldset>
      <legend>Repositories</legend>
      <div class="members">
        {#each members as member, i (i)}
          <div class="member" class:bare={existing}>
            <select bind:value={member.repo_id} onchange={() => selectRepo(member)} aria-label="Repository">
              {#each readyRepos as repo (repo.id)}
                <option value={repo.id}>{repo.id}</option>
              {/each}
            </select>
            {#if !existing}
              <span class="from">from</span>
              <input
                class="mono"
                bind:value={member.base_ref}
                placeholder="origin/main"
                aria-label="Base ref"
                required
              />
            {/if}
            <button
              type="button"
              class="icon"
              aria-label="Remove repository"
              title="Remove"
              disabled={members.length === 1}
              onclick={() => members.splice(i, 1)}><Icon name="x" size={14} /></button
            >
          </div>
        {/each}
      </div>
      <button
        type="button"
        class="ghost small add"
        disabled={members.length >= readyRepos.length}
        onclick={addMember}><Icon name="plus" size={14} />Add repository</button
      >
    </fieldset>

    {#if error}<p class="error">{error}</p>{/if}

    <div class="modal-actions">
      <button type="button" onclick={onclose} disabled={busy}>Cancel</button>
      <button class="primary" disabled={busy || !title.trim() || members.length === 0}>
        {busy ? step : 'Create room'}
      </button>
    </div>
  {/if}
</form>
</div>

<style>
  .modal {
    width: min(600px, calc(100vw - 32px));
  }

  form {
    display: flex;
    flex-direction: column;
    gap: 16px;
  }

  .head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin: -4px -8px 0 0;
  }

  .head h2 {
    font-size: var(--fs-lg);
  }

  legend {
    color: var(--ink-2);
    font-size: var(--fs-sm);
    font-weight: 500;
    margin-bottom: 5px;
    padding: 0;
  }

  .pair {
    display: flex;
    gap: 16px;
    align-items: flex-end;
  }

  .id input {
    width: 96px;
  }

  .segmented {
    display: inline-flex;
    padding: 2px;
    gap: 2px;
    border-radius: var(--r-md);
    background: var(--chrome);
  }

  .segmented label {
    flex-direction: row;
    height: 26px;
    padding: 0 12px;
    align-items: center;
    border-radius: var(--r-sm);
    color: var(--ink-2);
    font-size: var(--fs-base);
    cursor: pointer;
  }

  .segmented label:hover {
    color: var(--ink);
  }

  .segmented label.on {
    background: var(--surface);
    color: var(--ink);
    box-shadow: var(--shadow-raise);
  }

  .segmented label:has(input:focus-visible) {
    outline: 2px solid var(--accent);
  }

  .segmented input {
    position: absolute;
    opacity: 0;
    pointer-events: none;
  }

  .callout {
    display: flex;
    gap: 8px;
    align-items: flex-start;
    padding: 10px 12px;
    border-radius: var(--r-md);
    background: var(--warn-soft);
    color: var(--warn);
  }

  .callout :global(.icon) {
    margin-top: 2px;
  }

  .label-row {
    display: flex;
    gap: 10px;
    align-items: baseline;
  }

  .members {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .member {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto minmax(0, 1fr) 28px;
    align-items: center;
    gap: 8px;
  }

  .member.bare {
    grid-template-columns: minmax(0, 1fr) 28px;
  }

  .hint {
    color: var(--ink-3);
    font-size: var(--fs-sm);
    font-weight: 400;
  }

  .from {
    color: var(--ink-3);
    font-size: var(--fs-sm);
  }

  .add {
    margin-top: 6px;
    padding: 0 8px;
  }
</style>
