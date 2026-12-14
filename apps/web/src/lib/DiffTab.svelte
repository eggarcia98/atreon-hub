<script lang="ts">
  // Reviews one changed file of a room in a tab: the earlier version beside
  // the current one (or inline), editable, with Accept and Reject for the
  // whole file. A file with merge conflicts shows its blocks with buttons to
  // keep either side. Every action goes through Git on the server.
  import { onDestroy, onMount, tick, untrack } from 'svelte';
  import {
    api,
    ApiError,
    errorMessage,
    type ChangedFile,
    type FileData,
    type Original,
    type Room,
  } from './api';
  import { languageOf } from './codeEditor';
  import { ask } from './confirm.svelte';
  import type { ReviewEditor } from './diffEditor';
  import { layout } from './layout.svelte';
  import Icon from './Icon.svelte';
  import { changed, isDirty, parseDiff, roomTabs } from './roomTabs.svelte';

  let { tabKey, room, active }: { tabKey: string; room: Room; active: boolean } = $props();

  const MODE_KEY = 'atreon.diff.mode';
  // Each review tab is keyed by its tabKey, so it never changes.
  const ref = $derived(parseDiff(tabKey)!);
  const worktree = $derived(room.members.find((m) => m.repo_id === ref.repo)?.path ?? '');
  const abs = $derived(`${worktree}/${ref.path}`);
  const name = $derived(ref.path.split('/').pop() ?? ref.path);

  let file = $state<ChangedFile | null>(null);
  let gone = $state(false);
  let original = $state<Original | null>(null);
  let current = $state<Pick<FileData, 'kind' | 'writable' | 'size'> | null>(null);
  let mode = $state<'split' | 'inline'>(localStorage.getItem(MODE_KEY) === 'inline' ? 'inline' : 'split');
  const reviewMode = $derived(layout.phone ? 'inline' : mode);
  let error = $state('');
  let notice = $state('');
  let conflict = $state(false);
  let busy = $state(false);
  let host: HTMLDivElement | undefined = $state();
  let editor: ReviewEditor | null = null;
  let building = 0;

  const dirty = $derived(isDirty(tabKey));
  const editable = $derived(current?.kind === 'text' && !!current.writable);
  const isConflict = $derived(file?.kind === 'conflict');
  const reviewable = $derived(
    !!file &&
      (current === null || current.kind === 'text') &&
      (isConflict || original?.kind === 'text' || original?.kind === 'absent'),
  );

  async function build() {
    const ticket = ++building;
    const mode = reviewMode;
    const wrap = layout.phone;
    editor?.destroy();
    editor = null;
    await tick();
    if (!host || !file || !reviewable) return;
    host.replaceChildren();
    const d = roomTabs.drafts[tabKey];
    const common = {
      current: d?.text ?? '',
      language: languageOf(name),
      editable,
      onchange: (text: string) => {
        const dr = roomTabs.drafts[tabKey];
        if (dr) dr.text = text;
      },
      onsave: save,
    };
    const mod = await import('./diffEditor');
    if (ticket !== building) return;
    const made = isConflict
      ? await mod.createConflictEditor(host, common)
      : await mod.createDiff(host, {
          ...common,
          original: original?.kind === 'text' ? original.content : '',
          mode,
          wrap,
        });
    if (ticket !== building) {
      made.destroy();
    } else if (mode !== reviewMode || wrap !== layout.phone) {
      made.destroy();
      void build();
    } else {
      editor = made;
    }
  }

  /** Loads the change; `fresh` drops unsaved edits. */
  async function load(fresh: boolean) {
    error = '';
    conflict = false;
    try {
      const repos = await api.changes(room.id);
      const repo = repos.find((r) => r.repo_id === ref.repo);
      const list = ref.scope === 'branch' ? repo?.branch_files : repo?.uncommitted;
      file = list?.find((f) => f.path === ref.path) ?? null;
      gone = !file;
      if (!file) {
        editor?.destroy();
        editor = null;
        return;
      }
      original =
        file.kind === 'conflict'
          ? null
          : await api.changeOriginal(room.id, ref.repo, ref.path, ref.scope);
      let got: FileData | null = null;
      try {
        got = await api.readFile(abs);
      } catch (e) {
        if (!(e instanceof ApiError && e.status === 404)) throw e;
      }
      current = got ? { kind: got.kind, writable: got.writable, size: got.size } : null;
      if (fresh || !roomTabs.drafts[tabKey]) {
        const text = got?.content ?? '';
        roomTabs.drafts[tabKey] = { saved: text, text, version: got?.version ?? null };
      }
      await build();
    } catch (e) {
      error = errorMessage(e);
    }
  }

  async function save(): Promise<boolean> {
    const d = roomTabs.drafts[tabKey];
    if (!d || !editable || !d.version || busy) return false;
    if (d.text === d.saved) return true;
    busy = true;
    error = '';
    const text = d.text;
    try {
      const done = await api.writeFile(abs, d.version, text);
      d.saved = text;
      d.version = done.version;
      changed();
      return true;
    } catch (e) {
      if (e instanceof ApiError && e.code === 'file_changed') conflict = true;
      else error = errorMessage(e);
      return false;
    } finally {
      busy = false;
    }
  }

  async function act(what: 'accept' | 'unaccept' | 'reject') {
    if (what === 'reject') {
      const ok = await ask(
        ref.scope === 'branch'
          ? `Reject the branch's changes to ${ref.path}? The file goes back to the base version in the worktree (an uncommitted change to commit). A copy of the current file is kept in the room's .atreon/discarded folder.`
          : `Reject the changes to ${ref.path}? The file goes back to its last committed version${file?.kind === 'untracked' ? ' (it is removed, as it is new)' : ''}. A copy of the current file is kept in the room's .atreon/discarded folder.`,
        { confirmLabel: 'Reject changes', danger: true },
      );
      if (!ok) return;
    }
    if (what === 'accept' && dirty && !(await save())) return;
    busy = true;
    error = '';
    notice = '';
    try {
      if (what === 'accept') await api.acceptChange(room.id, ref.repo, ref.path, ref.scope);
      if (what === 'unaccept') await api.unacceptChange(room.id, ref.repo, ref.path, ref.scope);
      if (what === 'reject') {
        const r = await api.rejectChange(room.id, ref.repo, ref.path, ref.scope);
        notice = r.backup ? `Rejected. The previous file is saved as ${r.backup}` : 'Rejected.';
      }
      changed();
    } catch (e) {
      error = errorMessage(e);
    } finally {
      busy = false;
    }
    await load(true);
  }

  function setMode(m: 'split' | 'inline') {
    if (mode === m) return;
    mode = m;
    localStorage.setItem(MODE_KEY, m);
  }

  function onkeydown(e: KeyboardEvent) {
    if (active && (e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 's') {
      e.preventDefault();
      void save();
    }
  }

  $effect(() => {
    if (active && !layout.phone) editor?.focus();
  });

  $effect(() => {
    void reviewMode;
    void layout.phone;
    // The initial load builds the editor once it has the file and base text.
    untrack(() => {
      if (editor) void build();
    });
  });

  onMount(() => void load(false));
  onDestroy(() => {
    building++;
    editor?.destroy();
  });

  const KIND: Record<string, string> = {
    modified: 'Modified',
    added: 'Added',
    deleted: 'Deleted',
    renamed: 'Renamed',
    copied: 'Copied',
    type_changed: 'Type changed',
    untracked: 'New',
    conflict: 'Conflict',
  };
</script>

<svelte:window {onkeydown} />

<div class="diff" class:hidden={!active}>
  <header>
    <span class="path mono" title={abs}>{ref.path}</span>
    {#if file}
      <span class="kind {file.kind}">{KIND[file.kind]}</span>
      {#if file.added !== null || file.removed !== null}
        <span class="stat mono"><span class="add">+{file.added ?? 0}</span> <span class="del">−{file.removed ?? 0}</span></span>
      {/if}
      {#if ref.scope === 'uncommitted' && file.staged && !file.unstaged}
        <span class="accepted" title="Accepted: staged in Git"><Icon name="check" size={12} />Accepted</span>
      {/if}
    {/if}
    {#if dirty}<span class="dot" title="Unsaved changes" aria-label="Unsaved changes"></span>{/if}
    <span class="spacer"></span>
    <span class="scope muted small">{ref.scope === 'branch' ? 'Branch vs base' : 'Uncommitted'}</span>
    {#if file && !isConflict && reviewable && !layout.phone}
      <span class="seg" role="group" aria-label="Layout">
        <button class:on={mode === 'split'} onclick={() => setMode('split')} title="Side by side">Split</button>
        <button class:on={mode === 'inline'} onclick={() => setMode('inline')} title="Inline, with Accept and Reject per change">Inline</button>
      </span>
    {/if}
    {#if editable}
      <button class="small" disabled={!dirty || busy || conflict} title="Save (Ctrl+S)" onclick={save}>Save</button>
    {/if}
    {#if file}
      {#if ref.scope === 'uncommitted' && file.staged && !file.unstaged}
        <button class="small" disabled={busy} onclick={() => act('unaccept')} title="Take the file out of the index (git restore --staged)">Undo accept</button>
      {:else if ref.scope === 'uncommitted'}
        <button class="primary small" disabled={busy} onclick={() => act('accept')} title={isConflict ? 'Mark the conflict resolved (git add)' : 'Accept the file (git add)'}>
          <Icon name="check" size={13} />{isConflict ? 'Mark resolved' : 'Accept'}
        </button>
      {/if}
      <button class="danger small" disabled={busy} onclick={() => act('reject')} title="Put back the earlier version">
        Reject
      </button>
    {/if}
  </header>
  {#if conflict}
    <div class="banner warn">
      <Icon name="alert" size={14} />
      <span>The file changed on disk since you opened it. Reload to see the new version; your edits here will be lost.</span>
      <button class="small" onclick={() => load(true)}>Reload</button>
    </div>
  {/if}
  {#if error}<div class="banner bad"><Icon name="alert-circle" size={14} /><span>{error}</span></div>{/if}
  {#if notice}<div class="banner"><Icon name="info" size={14} /><span class="mono-wrap">{notice}</span></div>{/if}
  <div class="body">
    <div class="editor" bind:this={host} class:hidden={!reviewable}></div>
    {#if gone}
      <p class="placeholder">No changes left in this file.</p>
    {:else if !file && !error}
      <p class="placeholder"><span class="spinner"></span>Loading…</p>
    {:else if file && !reviewable && (original || current)}
      <p class="placeholder">This change cannot be shown as text (binary or too large). Accept or reject it as a whole.</p>
    {/if}
  </div>
</div>

<style>
  .diff {
    position: absolute;
    inset: 0;
    display: flex;
    flex-direction: column;
    background: var(--surface);
    border: 1px solid var(--line);
    border-radius: var(--r-md);
    overflow: hidden;
  }

  .diff.hidden {
    display: none;
  }

  header {
    display: flex;
    align-items: center;
    gap: 8px;
    min-height: 38px;
    padding: 0 10px;
    border-bottom: 1px solid var(--line);
    flex-shrink: 0;
  }

  :global(html.phone) header {
    flex-wrap: wrap;
    gap: 4px;
    padding: 4px 6px;
  }

  :global(html.phone) .path {
    flex-basis: 100%;
    white-space: normal;
    overflow-wrap: anywhere;
    direction: ltr;
  }

  .path {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    direction: rtl;
    text-align: left;
    color: var(--ink-2);
    font-size: var(--fs-sm);
  }

  .spacer {
    flex: 1;
  }

  .kind {
    font-size: var(--fs-xs);
    padding: 1px 6px;
    border-radius: 999px;
    background: var(--sunken);
    color: var(--ink-2);
    white-space: nowrap;
  }

  .kind.added,
  .kind.untracked {
    background: var(--ok-soft);
    color: var(--ok);
  }

  .kind.deleted,
  .kind.conflict {
    background: var(--danger-soft);
    color: var(--danger);
  }

  .stat {
    font-size: var(--fs-xs);
    white-space: nowrap;
  }

  .add {
    color: var(--ok);
  }

  .del {
    color: var(--danger);
  }

  .accepted {
    display: inline-flex;
    align-items: center;
    gap: 3px;
    font-size: var(--fs-xs);
    color: var(--ok);
  }

  .dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--accent);
    flex-shrink: 0;
  }

  .scope {
    white-space: nowrap;
  }

  .seg {
    display: inline-flex;
    border: 1px solid var(--line);
    border-radius: var(--r-sm);
    overflow: hidden;
  }

  .seg button {
    height: 24px;
    padding: 0 8px;
    border: none;
    border-radius: 0;
    box-shadow: none;
    background: transparent;
    font-size: var(--fs-xs);
    color: var(--ink-3);
  }

  .seg button.on {
    background: var(--sunken);
    color: var(--ink);
  }

  .banner {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 6px 10px;
    font-size: var(--fs-sm);
    border-bottom: 1px solid var(--line);
  }

  .banner.warn {
    background: var(--warn-soft);
  }

  .banner.bad {
    color: var(--danger);
  }

  .mono-wrap {
    word-break: break-all;
  }

  .body {
    position: relative;
    flex: 1;
    min-height: 0;
  }

  .editor {
    position: absolute;
    inset: 0;
    overflow: auto;
  }

  .editor.hidden {
    visibility: hidden;
  }

  .editor :global(.cm-mergeView) {
    min-height: 100%;
  }

  .editor :global(.cm-editor) {
    min-height: 100%;
  }

  .placeholder {
    position: absolute;
    inset: 0;
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 8px;
    margin: 0;
    color: var(--ink-3);
  }
</style>
