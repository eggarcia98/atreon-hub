<script lang="ts">
  // The room's Git changes, per worktree: conflicts, uncommitted files and
  // what the branch changed since its base. A click opens the file in a
  // review tab; hovering a row offers Accept and Reject at once.
  import { api, errorMessage, isConnectionError, type ChangedFile, type ChangeScope, type RepoChanges, type Room } from './api';
  import { ask } from './confirm.svelte';
  import Icon from './Icon.svelte';
  import { activeFile, changed, diffKey, openFile, roomTabs } from './roomTabs.svelte';

  let { room }: { room: Room } = $props();

  let repos = $state<RepoChanges[] | null>(null);
  let error = $state('');
  let busy = $state(false);
  let showBranch = $state<Record<string, boolean>>({});

  async function refresh() {
    try {
      repos = await api.changes(room.id);
      error = '';
    } catch (e) {
      if (!isConnectionError(e)) error = errorMessage(e);
    }
  }

  $effect(() => {
    void roomTabs.changesTick;
    void refresh();
    const timer = setInterval(() => {
      if (document.visibilityState === 'visible') void refresh();
    }, 5000);
    return () => clearInterval(timer);
  });

  const shown = $derived(activeFile(room.id));
  const LETTER: Record<string, string> = {
    modified: 'M',
    added: 'A',
    deleted: 'D',
    renamed: 'R',
    copied: 'C',
    type_changed: 'T',
    untracked: 'U',
    conflict: '!',
  };
  const OPERATION: Record<string, string> = {
    merge: 'Merging',
    rebase: 'Rebasing',
    'cherry-pick': 'Cherry-picking',
    revert: 'Reverting',
  };

  const open = (repo: string, scope: ChangeScope, f: ChangedFile) =>
    openFile(room.id, diffKey({ scope, repo, path: f.path }));

  async function quick(repo: string, f: ChangedFile, what: 'accept' | 'reject', scope: ChangeScope) {
    if (what === 'reject') {
      const ok = await ask(
        `Reject the changes to ${f.path}? A copy of the current file is kept in the room's .atreon/discarded folder.`,
        { confirmLabel: 'Reject changes', danger: true },
      );
      if (!ok) return;
    }
    busy = true;
    try {
      if (what === 'accept') await api.acceptChange(room.id, repo, f.path, scope);
      else await api.rejectChange(room.id, repo, f.path, scope);
      // Unsaved edits of an open review tab no longer match the file.
      delete roomTabs.drafts[diffKey({ scope, repo, path: f.path })];
      changed();
    } catch (e) {
      error = errorMessage(e);
    } finally {
      busy = false;
    }
  }

  const name = (p: string) => p.split('/').pop() ?? p;
  const dir = (p: string) => (p.includes('/') ? p.slice(0, p.lastIndexOf('/')) : '');
</script>

{#snippet row(repo: string, f: ChangedFile, scope: ChangeScope)}
  {@const key = diffKey({ scope, repo, path: f.path })}
  {@const accepted = scope === 'uncommitted' && f.staged && !f.unstaged}
  <div class="row" class:current={shown === key}>
    <button class="file" onclick={() => open(repo, scope, f)} title={f.orig_path ? `${f.orig_path} → ${f.path}` : f.path}>
      <span class="letter {f.kind}">{LETTER[f.kind]}</span>
      <span class="name" class:struck={f.kind === 'deleted'}>{name(f.path)}</span>
      <span class="dir">{dir(f.path)}</span>
      {#if accepted}<span class="ok" title="Accepted"><Icon name="check" size={12} /></span>{/if}
      {#if f.added !== null && f.kind !== 'conflict'}
        <span class="stat mono"><span class="add">+{f.added}</span>{#if f.removed}<span class="del">−{f.removed}</span>{/if}</span>
      {/if}
    </button>
    <span class="quick">
      {#if scope === 'uncommitted' && !accepted && f.kind !== 'conflict'}
        <button class="mini" disabled={busy} title="Accept (git add)" aria-label="Accept {f.path}" onclick={() => quick(repo, f, 'accept', scope)}>
          <Icon name="check" size={12} />
        </button>
      {/if}
      {#if f.kind !== 'conflict'}
        <button class="mini" disabled={busy} title="Reject: put back the earlier version" aria-label="Reject {f.path}" onclick={() => quick(repo, f, 'reject', scope)}>
          <Icon name="resume" size={12} />
        </button>
      {/if}
    </span>
  </div>
{/snippet}

<div class="changes">
  {#if error}<p class="error small">{error}</p>{/if}
  {#if repos === null && !error}
    <p class="muted small">Loading…</p>
  {/if}
  {#each repos ?? [] as r (r.repo_id)}
    {@const conflicts = r.uncommitted.filter((f) => f.kind === 'conflict')}
    {@const pending = r.uncommitted.filter((f) => f.kind !== 'conflict')}
    <section>
      <div class="repo">
        {#if repos && repos.length > 1}
          <strong>{r.repo_id}</strong>
        {/if}
        <Icon name="branch" size={13} />
        <span class="branch" title="{r.repo_id} · {r.branch ?? 'detached'}">{r.branch ?? 'detached'}</span>
        <span class="counts" title="Commits ahead of and behind {r.base}">
          {#if r.ahead}<span>↑{r.ahead}</span>{/if}{#if r.behind}<span>↓{r.behind}</span>{/if}
        </span>
      </div>
      {#if r.operation}
        <p class="op"><Icon name="alert" size={12} />{OPERATION[r.operation]} in progress</p>
      {/if}
      {#if conflicts.length}
        <p class="group bad">Conflicts <span class="n">{conflicts.length}</span></p>
        {#each conflicts as f (f.path)}{@render row(r.repo_id, f, 'uncommitted')}{/each}
      {/if}
      <p class="group">Uncommitted <span class="n">{pending.length}</span></p>
      {#each pending as f (f.path)}{@render row(r.repo_id, f, 'uncommitted')}{/each}
      {#if !pending.length && !conflicts.length}<p class="muted small none">Nothing uncommitted.</p>{/if}
      <button class="group toggle" onclick={() => (showBranch[r.repo_id] = !showBranch[r.repo_id])} aria-expanded={!!showBranch[r.repo_id]}>
        <Icon name={showBranch[r.repo_id] ? 'chevron-down' : 'chevron-right'} size={12} />
        Branch vs {r.base} <span class="n">{r.branch_files.length}</span>
      </button>
      {#if showBranch[r.repo_id]}
        {#each r.branch_files as f (f.path)}{@render row(r.repo_id, f, 'branch')}{/each}
        {#if !r.branch_files.length}<p class="muted small none">No commits on the branch yet.</p>{/if}
      {/if}
      {#if r.truncated}<p class="muted small none">Only the first 1000 files are listed.</p>{/if}
    </section>
  {:else}
    {#if repos}<p class="muted small none">This room has no worktree.</p>{/if}
  {/each}
</div>

<style>
  .changes {
    padding: 4px 0;
  }

  section + section {
    border-top: 1px solid var(--line);
    margin-top: 6px;
    padding-top: 4px;
  }

  .repo {
    display: grid;
    grid-template-columns: auto minmax(0, 1fr) auto;
    align-items: center;
    gap: 2px 6px;
    padding: 4px 10px;
    color: var(--ink-2);
    font-size: var(--fs-sm);
  }

  .repo strong {
    grid-column: 1 / -1;
    overflow-wrap: anywhere;
    color: var(--ink);
  }

  .branch {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-weight: 500;
    color: var(--ink);
  }

  .counts {
    display: flex;
    gap: 6px;
    font-size: var(--fs-xs);
    color: var(--ink-3);
  }

  .op {
    display: flex;
    align-items: center;
    gap: 5px;
    margin: 2px 10px 4px;
    padding: 3px 8px;
    border-radius: var(--r-sm);
    background: var(--warn-soft);
    color: var(--warn);
    font-size: var(--fs-xs);
  }

  .group {
    display: flex;
    align-items: center;
    gap: 5px;
    margin: 6px 0 2px;
    padding: 0 10px;
    font-size: var(--fs-xs);
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.04em;
    color: var(--ink-3);
  }

  .group.bad {
    color: var(--danger);
  }

  .toggle {
    width: 100%;
    height: 22px;
    border: none;
    background: transparent;
    box-shadow: none;
    justify-content: flex-start;
    text-transform: none;
    letter-spacing: 0;
  }

  .n {
    font-weight: 400;
  }

  .none {
    margin: 2px 10px 4px 24px;
  }

  .row {
    position: relative;
    display: flex;
    align-items: center;
  }

  .row:hover,
  .row.current {
    background: var(--chrome-hover);
  }

  .row.current {
    background: var(--accent-soft);
  }

  .file {
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: center;
    gap: 6px;
    height: 24px;
    padding: 0 8px 0 14px;
    border: none;
    border-radius: 0;
    background: transparent;
    box-shadow: none;
    justify-content: flex-start;
    font-weight: 400;
    color: var(--ink);
    font-size: var(--fs-sm);
  }

  .letter {
    width: 12px;
    flex-shrink: 0;
    font-family: var(--font-mono);
    font-size: var(--fs-xs);
    font-weight: 600;
    color: var(--warn);
  }

  .letter.added,
  .letter.untracked {
    color: var(--ok);
  }

  .letter.deleted,
  .letter.conflict {
    color: var(--danger);
  }

  .name {
    white-space: nowrap;
  }

  .struck {
    text-decoration: line-through;
    color: var(--ink-3);
  }

  .dir {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    direction: rtl;
    text-align: left;
    color: var(--ink-3);
    font-size: var(--fs-xs);
  }

  .ok {
    display: inline-flex;
    color: var(--ok);
  }

  .stat {
    display: flex;
    gap: 4px;
    font-size: var(--fs-xs);
  }

  .add {
    color: var(--ok);
  }

  .del {
    color: var(--danger);
  }

  .quick {
    position: absolute;
    right: 4px;
    display: none;
    gap: 2px;
    background: var(--chrome-hover);
  }

  .row:hover .quick {
    display: flex;
  }

  :global(html.phone) {
    .quick {
      position: static;
      display: flex;
      padding-inline-end: 4px;
      background: transparent;
    }

    .file {
      height: auto;
      min-width: 0;
    }

    .name {
      overflow: hidden;
      text-overflow: ellipsis;
    }

    .mini {
      width: 44px;
    }
  }

  .mini {
    width: 22px;
    height: 22px;
    padding: 0;
  }

  p {
    margin: 0;
  }

  .error {
    padding: 4px 10px;
  }
</style>
