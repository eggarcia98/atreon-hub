<script lang="ts" module>
  // The open file outlives the view, so unsaved edits survive a visit to
  // another place.
  type OpenFile = {
    root: string;
    path: string;
    name: string;
    kind: 'text' | 'binary' | 'too_large';
    size: number;
    writable: boolean;
    /** Content as last loaded or saved. */
    saved: string;
    /** Content in the editor. */
    text: string;
    version: string | null;
  };

  const doc = $state({ file: null as OpenFile | null });
</script>

<script lang="ts">
  // Files: a tree of server-defined roots (room worktrees, the room's
  // .atreon, the agents' configuration) and an editor for the open file.
  import MarkdownIt from 'markdown-it';
  import { onDestroy, onMount, tick } from 'svelte';
  import { ApiError, api, errorMessage, type FileRoot } from '../lib/api';
  import { createEditor, languageOf, type CodeEditor } from '../lib/codeEditor';
  import { data, isOpen } from '../lib/data.svelte';
  import FileTreeNode from '../lib/FileTreeNode.svelte';
  import Icon from '../lib/Icon.svelte';
  import { ui } from '../lib/router.svelte';

  let roots = $state<FileRoot[]>([]);
  let loadingRoots = $state(true);
  let rootsError = $state('');
  let editorError = $state('');
  let expanded = $state<Record<string, boolean>>({});

  let fileError = $state('');
  let opening = $state(false);
  let saving = $state(false);
  let conflict = $state(false);
  let preview = $state(false);

  let host = $state<HTMLDivElement>();
  let editor: CodeEditor | null = null;

  const file = $derived(doc.file);
  const dirty = $derived(!!file && file.kind === 'text' && file.text !== file.saved);
  const isMarkdown = $derived(!!file && languageOf(file.name) === 'md');
  const selected = $derived(file ? `${file.root}\n${file.path}` : null);
  const rootOf = $derived(new Map(roots.map((r) => [r.id, r])));
  const readOnly = $derived(!file || !file.writable);

  // Open rooms with their roots, newest first, then the agents' config.
  const roomGroups = $derived(
    [...data.rooms]
      .filter(isOpen)
      .sort((a, b) => b.id - a.id)
      .map((room) => ({ room, roots: roots.filter((r) => r.room === room.id) }))
      .filter((g) => g.roots.length > 0),
  );
  const agentRoots = $derived(roots.filter((r) => r.kind === 'agent'));

  async function loadRoots() {
    loadingRoots = true;
    rootsError = '';
    try {
      roots = (await api.fileRoots()).roots;
    } catch (e) {
      rootsError = errorMessage(e);
    } finally {
      loadingRoots = false;
    }
  }

  function confirmDiscard(): boolean {
    return !dirty || confirm(`Discard unsaved changes to ${file?.name}?`);
  }

  async function open(root: string, path: string, force = false) {
    if (!force && file && file.root === root && file.path === path) return;
    if (!force && !confirmDiscard()) return;
    opening = true;
    fileError = '';
    conflict = false;
    try {
      const got = await api.readFile(root, path);
      const name = path.split('/').pop() ?? path;
      const text = got.content ?? '';
      doc.file = {
        root,
        path,
        name,
        kind: got.kind,
        size: got.size,
        writable: got.writable && (rootOf.get(root)?.writable ?? false),
        saved: text,
        text,
        version: got.version,
      };
      if (languageOf(name) !== 'md') preview = false;
      await show();
    } catch (e) {
      fileError = errorMessage(e);
    } finally {
      opening = false;
    }
  }

  /** Puts the open file in the editor. */
  async function show() {
    await tick();
    const f = doc.file;
    if (!editor || !f || f.kind !== 'text') return;
    try {
      await editor.load(f.text, languageOf(f.name), !f.writable);
    } catch (e) {
      editorError = `The editor could not show this file: ${errorMessage(e)}`;
      console.error(e);
    }
  }

  async function save() {
    const f = doc.file;
    if (!f || !f.writable || !f.version || saving || f.text === f.saved) return;
    saving = true;
    fileError = '';
    const text = f.text;
    try {
      const done = await api.writeFile(f.root, f.path, f.version, text);
      f.saved = text;
      f.version = done.version;
      f.size = done.size;
      conflict = false;
    } catch (e) {
      if (e instanceof ApiError && e.code === 'file_changed') conflict = true;
      else fileError = errorMessage(e);
    } finally {
      saving = false;
    }
  }

  function reload() {
    if (!file) return;
    if (!conflict && !confirmDiscard()) return;
    open(file.root, file.path, true);
  }

  function onkeydown(e: KeyboardEvent) {
    // Ctrl/Cmd+S outside the editor (for example after clicking the header).
    if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 's' && file) {
      e.preventDefault();
      save();
    }
  }

  function onbeforeunload(e: BeforeUnloadEvent) {
    if (dirty) e.preventDefault();
  }

  // Markdown preview: raw HTML in the file is shown as text, never run, and
  // images are not fetched.
  const md = new MarkdownIt({ html: false, linkify: true });
  md.renderer.rules.image = (tokens, i) =>
    `<span class="img-alt">[image: ${md.utils.escapeHtml(tokens[i].content || 'untitled')}]</span>`;
  const defaultLink =
    md.renderer.rules.link_open ?? ((tokens, i, options, _env, self) => self.renderToken(tokens, i, options));
  md.renderer.rules.link_open = (tokens, i, options, env, self) => {
    tokens[i].attrSet('target', '_blank');
    tokens[i].attrSet('rel', 'noopener noreferrer');
    return defaultLink(tokens, i, options, env, self);
  };
  const rendered = $derived(preview && file && isMarkdown ? md.render(file.text) : '');

  function size(bytes: number): string {
    if (bytes < 1024) return `${bytes} B`;
    if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
    return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
  }

  const rootLabel = $derived.by(() => {
    if (!file) return '';
    const r = rootOf.get(file.root);
    if (!r) return '';
    if (r.room !== null) return `#${r.room} · ${r.label}`;
    return r.label;
  });

  onMount(async () => {
    // The tree does not depend on the editor: a broken editor must not
    // leave the tree loading forever.
    try {
      editor = host
        ? createEditor(
            host,
            (text) => {
              if (doc.file) doc.file.text = text;
            },
            save,
          )
        : null;
    } catch (e) {
      editorError = `The editor could not start: ${errorMessage(e)}`;
      console.error(e);
    }
    await loadRoots();
    const reveal = ui.revealRoot;
    ui.revealRoot = null;
    if (reveal) expanded[reveal] = true;
    else if (roomGroups[0]) expanded[roomGroups[0].roots[0].id] = true;
    await show();
  });

  onDestroy(() => editor?.destroy());
</script>

<svelte:window {onkeydown} {onbeforeunload} />

<div class="files">
  <nav class="tree" aria-label="Files">
    <div class="tree-head">
      <span>Files</span>
      <button class="icon" title="Refresh" aria-label="Refresh" onclick={loadRoots} disabled={loadingRoots}>
        <Icon name="refresh" size={14} />
      </button>
    </div>
    <div class="tree-body">
      {#if rootsError}
        <div class="empty">
          <p class="notice bad">Could not list the folders: {rootsError}</p>
          <button class="small" onclick={loadRoots}>Retry</button>
        </div>
      {:else if loadingRoots && roots.length === 0}
        <p class="empty loading"><span class="spinner"></span>Loading folders…</p>
      {:else}
        {#each roomGroups as g (g.room.id)}
          <section>
            <h3 title={g.room.title}><span class="num">#{g.room.id}</span>{g.room.title}</h3>
            <ul>
              {#each g.roots as r (r.id)}
                <FileTreeNode
                  root={r.id}
                  path=""
                  name={r.label}
                  label={r.label}
                  kind="dir"
                  depth={0}
                  {selected}
                  onopen={open}
                  bind:expanded={expanded[r.id]}
                />
              {/each}
            </ul>
          </section>
        {/each}
        {#if agentRoots.length > 0}
          <section>
            <h3>Agent config</h3>
            <ul>
              {#each agentRoots as r (r.id)}
                <FileTreeNode
                  root={r.id}
                  path=""
                  name={r.label}
                  label={r.label}
                  kind="dir"
                  depth={0}
                  {selected}
                  onopen={open}
                  bind:expanded={expanded[r.id]}
                />
              {/each}
            </ul>
          </section>
        {/if}
        {#if roomGroups.length === 0 && agentRoots.length === 0}
          <p class="empty">No open rooms or agent configuration to show.</p>
        {/if}
      {/if}
    </div>
  </nav>

  <section class="pane">
    {#if file}
      <header>
        <Icon name="file" size={15} />
        <div class="where" title={`${rootLabel} / ${file.path}`}>
          <span class="root">{rootLabel}</span>
          <span class="sep">/</span>
          <span class="path mono">{file.path}</span>
        </div>
        {#if dirty}<span class="dot" title="Unsaved changes" aria-label="Unsaved changes"></span>{/if}
        <div class="actions">
          {#if !file.writable && file.kind === 'text'}
            <span class="badge" title="This file cannot be edited here">
              <Icon name="lock" size={12} />Read-only
            </span>
          {/if}
          {#if isMarkdown}
            <button
              class="ghost small"
              class:on={preview}
              aria-pressed={preview}
              title="Show the rendered Markdown"
              onclick={() => (preview = !preview)}
            >
              <Icon name="eye" size={14} />Preview
            </button>
          {/if}
          {#if file.writable}
            <button
              class="primary small"
              disabled={!dirty || saving || conflict}
              title="Save (Ctrl+S)"
              onclick={save}
            >
              {saving ? 'Saving…' : 'Save'}
            </button>
          {/if}
        </div>
      </header>
      {#if conflict}
        <div class="banner warn">
          <Icon name="alert" size={14} />
          <span>The file changed on disk since you opened it. Reload it to see the new version; your edits here will be lost.</span>
          <button class="small" onclick={reload}>Reload</button>
        </div>
      {/if}
      {#if fileError}<div class="banner bad"><Icon name="alert-circle" size={14} /><span>{fileError}</span></div>{/if}
    {:else if fileError}
      <div class="banner bad"><Icon name="alert-circle" size={14} /><span>{fileError}</span></div>
    {/if}

    {#if editorError}<div class="banner bad"><Icon name="alert-circle" size={14} /><span>{editorError}</span></div>{/if}
    <div class="body">
      <!-- The editor stays mounted; other content covers it. -->
      <div class="editor" bind:this={host} class:hidden={!file || file.kind !== 'text' || (preview && isMarkdown)}></div>
      {#if !file}
        <div class="placeholder">
          <Icon name="files" size={28} />
          <p class="opening">{#if opening}<span class="spinner"></span>Opening…{:else}Choose a file to read or edit it.{/if}</p>
        </div>
      {:else if file.kind === 'binary'}
        <div class="placeholder">
          <Icon name="file" size={28} />
          <p>This is not a text file ({size(file.size)}).</p>
        </div>
      {:else if file.kind === 'too_large'}
        <div class="placeholder">
          <Icon name="file" size={28} />
          <p>This file is {size(file.size)}; the file explorer opens files up to 2 MB.</p>
        </div>
      {:else if preview && isMarkdown}
        <!-- Rendered without raw HTML (html: false), so file content cannot inject markup. -->
        <article class="preview">{@html rendered}</article>
      {/if}
    </div>
  </section>
</div>

<style>
  .files {
    display: grid;
    grid-template-columns: 280px minmax(0, 1fr);
    height: 100%;
    min-height: 0;
  }

  .tree {
    display: flex;
    flex-direction: column;
    min-height: 0;
    border-right: 1px solid var(--line);
    background: var(--chrome);
  }

  .tree-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    height: 40px;
    padding: 0 8px 0 14px;
    border-bottom: 1px solid var(--line);
    color: var(--ink-2);
    font-size: var(--fs-sm);
    font-weight: 600;
  }

  .tree-body {
    flex: 1;
    overflow: auto;
    padding: 6px;
  }

  .tree-body ul {
    list-style: none;
    margin: 0;
    padding: 0;
  }

  .tree-body section + section {
    margin-top: 10px;
  }

  h3 {
    display: flex;
    gap: 6px;
    margin: 4px 6px 2px;
    color: var(--ink-3);
    font-size: var(--fs-xs);
    font-weight: 600;
    letter-spacing: 0.02em;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .num {
    font-variant-numeric: tabular-nums;
  }

  .empty {
    margin: 10px 8px;
    color: var(--ink-3);
    font-size: var(--fs-sm);
  }

  .opening {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .empty.loading {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .pane {
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
    background: var(--surface);
  }

  header {
    display: flex;
    align-items: center;
    gap: 8px;
    height: 40px;
    padding: 0 10px 0 14px;
    border-bottom: 1px solid var(--line);
    color: var(--ink-2);
  }

  .where {
    display: flex;
    align-items: baseline;
    gap: 6px;
    min-width: 0;
    overflow: hidden;
    white-space: nowrap;
  }

  .where .root {
    color: var(--ink-3);
    font-size: var(--fs-sm);
  }

  .where .sep {
    color: var(--line-strong);
  }

  .where .path {
    overflow: hidden;
    text-overflow: ellipsis;
    color: var(--ink);
    font-size: var(--fs-sm);
  }

  .dot {
    width: 8px;
    height: 8px;
    flex: none;
    border-radius: 50%;
    background: var(--ink-2);
  }

  .actions {
    display: flex;
    align-items: center;
    gap: 6px;
    margin-left: auto;
  }

  .badge {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 2px 7px;
    border: 1px solid var(--line);
    border-radius: 999px;
    color: var(--ink-3);
    font-size: var(--fs-xs);
  }

  button.on {
    background: var(--accent-soft);
    color: var(--accent);
  }

  .banner {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 8px 14px;
    border-bottom: 1px solid var(--line);
    font-size: var(--fs-sm);
  }

  .banner span {
    flex: 1;
  }

  .banner.warn {
    background: var(--warn-soft);
    color: var(--warn);
  }

  .banner.bad {
    background: var(--danger-soft);
    color: var(--danger);
  }

  .body {
    position: relative;
    flex: 1;
    min-height: 0;
  }

  .editor {
    position: absolute;
    inset: 0;
  }

  .editor.hidden {
    visibility: hidden;
  }

  .placeholder {
    position: absolute;
    inset: 0;
    display: grid;
    place-content: center;
    justify-items: center;
    gap: 8px;
    color: var(--ink-3);
    background: var(--surface);
  }

  .placeholder p {
    margin: 0;
    font-size: var(--fs-base);
  }

  .preview {
    position: absolute;
    inset: 0;
    overflow: auto;
    padding: 24px 32px 48px;
    background: var(--surface);
    color: var(--ink);
    font-size: var(--fs-md);
    line-height: 1.65;
  }

  .preview > :global(*) {
    max-width: 780px;
  }

  .preview :global(h1),
  .preview :global(h2),
  .preview :global(h3) {
    margin: 1.4em 0 0.5em;
    line-height: 1.3;
  }

  .preview :global(h1) {
    font-size: 1.6em;
  }

  .preview :global(h2) {
    padding-bottom: 0.25em;
    border-bottom: 1px solid var(--line);
    font-size: 1.3em;
  }

  .preview :global(h3) {
    font-size: 1.1em;
  }

  .preview :global(:first-child) {
    margin-top: 0;
  }

  .preview :global(a) {
    color: var(--accent);
  }

  .preview :global(code) {
    padding: 1px 4px;
    border-radius: 4px;
    background: var(--sunken);
    font-family: var(--font-mono);
    font-size: 0.88em;
  }

  .preview :global(pre) {
    overflow: auto;
    padding: 12px 14px;
    border: 1px solid var(--line);
    border-radius: var(--r-md);
    background: var(--sunken);
  }

  .preview :global(pre code) {
    padding: 0;
    background: none;
  }

  .preview :global(blockquote) {
    margin: 0;
    padding-left: 14px;
    border-left: 3px solid var(--line-strong);
    color: var(--ink-2);
  }

  .preview :global(table) {
    border-collapse: collapse;
  }

  .preview :global(th),
  .preview :global(td) {
    padding: 5px 10px;
    border: 1px solid var(--line);
  }

  .preview :global(.img-alt) {
    color: var(--ink-3);
    font-style: italic;
  }
</style>
