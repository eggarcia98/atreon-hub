<script lang="ts">
  // One file opened from a room's explorer, in its own tab. It stays
  // mounted while other tabs are shown; unsaved edits live in roomTabs, so
  // they also survive switching sessions.
  import { onDestroy, onMount, tick } from 'svelte';
  import { api, ApiError, errorMessage, type FileData } from './api';
  import { createEditor, languageOf, type CodeEditor } from './codeEditor';
  import Icon from './Icon.svelte';
  import { isDirty, roomTabs } from './roomTabs.svelte';

  let { path, active }: { path: string; active: boolean } = $props();

  const name = $derived(path.split('/').pop() ?? path);
  let meta = $state<Pick<FileData, 'kind' | 'size' | 'writable'> | null>(null);
  let error = $state('');
  let conflict = $state(false);
  let saving = $state(false);
  let host: HTMLDivElement | undefined = $state();
  let editor: CodeEditor | null = null;

  const draft = $derived(roomTabs.drafts[path]);
  const dirty = $derived(isDirty(path));

  async function load(fresh: boolean) {
    error = '';
    conflict = false;
    try {
      const got = await api.readFile(path);
      meta = { kind: got.kind, size: got.size, writable: got.writable };
      const kept = roomTabs.drafts[path];
      if (fresh || !kept) {
        const text = got.content ?? '';
        roomTabs.drafts[path] = { saved: text, text, version: got.version };
      }
      await tick();
      if (editor && meta.kind === 'text') {
        await editor.load(roomTabs.drafts[path].text, languageOf(name), !meta.writable);
      }
    } catch (e) {
      error = errorMessage(e);
    }
  }

  async function save() {
    const d = roomTabs.drafts[path];
    if (!d || !meta?.writable || !d.version || saving || d.text === d.saved) return;
    saving = true;
    error = '';
    const text = d.text;
    try {
      const done = await api.writeFile(path, d.version, text);
      d.saved = text;
      d.version = done.version;
      if (meta) meta.size = done.size;
    } catch (e) {
      if (e instanceof ApiError && e.code === 'file_changed') conflict = true;
      else error = errorMessage(e);
    } finally {
      saving = false;
    }
  }

  function onkeydown(e: KeyboardEvent) {
    if (active && (e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 's') {
      e.preventDefault();
      void save();
    }
  }

  $effect(() => {
    if (active) editor?.focus();
  });

  onMount(() => {
    try {
      if (host) {
        editor = createEditor(
          host,
          (text) => {
            const d = roomTabs.drafts[path];
            if (d) d.text = text;
          },
          save,
        );
      }
    } catch (e) {
      error = `The editor could not start: ${errorMessage(e)}`;
    }
    void load(false);
  });

  onDestroy(() => editor?.destroy());

  function size(bytes: number): string {
    if (bytes < 1024) return `${bytes} B`;
    if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
    return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
  }
</script>

<svelte:window {onkeydown} />

<div class="file" class:hidden={!active}>
  <header>
    <span class="path mono" title={path}>{path}</span>
    {#if dirty}<span class="dot" title="Unsaved changes" aria-label="Unsaved changes"></span>{/if}
    {#if meta && !meta.writable && meta.kind === 'text'}
      <span class="badge" title="This file cannot be edited here"><Icon name="lock" size={12} />Read-only</span>
    {/if}
    {#if meta?.writable}
      <button class="primary small" disabled={!dirty || saving || conflict} title="Save (Ctrl+S)" onclick={save}>
        {saving ? 'Saving…' : 'Save'}
      </button>
    {/if}
  </header>
  {#if conflict}
    <div class="banner warn">
      <Icon name="alert" size={14} />
      <span>The file changed on disk since you opened it. Reload it to see the new version; your edits here will be lost.</span>
      <button class="small" onclick={() => load(true)}>Reload</button>
    </div>
  {/if}
  {#if error}<div class="banner bad"><Icon name="alert-circle" size={14} /><span>{error}</span></div>{/if}
  <div class="body">
    <div class="editor" bind:this={host} class:hidden={meta?.kind !== 'text'}></div>
    {#if !meta && !error}
      <p class="placeholder"><span class="spinner"></span>Opening…</p>
    {:else if meta?.kind === 'binary'}
      <p class="placeholder">This is not a text file ({size(meta.size)}).</p>
    {:else if meta?.kind === 'too_large'}
      <p class="placeholder">This file is too large to open here ({size(meta.size)}).</p>
    {/if}
  </div>
</div>

<style>
  .file {
    position: absolute;
    inset: 0;
    display: flex;
    flex-direction: column;
    background: var(--surface);
    border: 1px solid var(--line);
    border-radius: var(--r-md);
    overflow: hidden;
  }

  .file.hidden {
    display: none;
  }

  header {
    display: flex;
    align-items: center;
    gap: 8px;
    height: 38px;
    padding: 0 10px;
    border-bottom: 1px solid var(--line);
    flex-shrink: 0;
  }

  .path {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    direction: rtl;
    text-align: left;
    color: var(--ink-3);
    font-size: var(--fs-sm);
  }

  .dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--accent);
    flex-shrink: 0;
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

  .body {
    position: relative;
    flex: 1;
    min-height: 0;
  }

  .editor {
    position: absolute;
    inset: 0;
    overflow: hidden;
  }

  .editor.hidden {
    visibility: hidden;
  }

  .placeholder {
    display: flex;
    align-items: center;
    gap: 8px;
    justify-content: center;
    height: 100%;
    margin: 0;
    color: var(--ink-3);
  }
</style>
