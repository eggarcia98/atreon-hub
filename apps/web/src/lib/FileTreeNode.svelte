<script lang="ts" module>
  import type { IconName } from './Icon.svelte';

  const CODE = new Set([
    'js', 'mjs', 'cjs', 'jsx', 'ts', 'mts', 'cts', 'tsx', 'rs', 'html', 'htm', 'css', 'json',
    'jsonc', 'py', 'yaml', 'yml', 'toml', 'svelte', 'vue', 'sh', 'go', 'java', 'c', 'h', 'cpp',
    'sql', 'xml',
  ]);
  const TEXT = new Set(['md', 'markdown', 'mdx', 'txt', 'rst', 'log']);

  export function fileIcon(name: string): IconName {
    const dot = name.lastIndexOf('.');
    const ext = dot < 0 ? '' : name.slice(dot + 1).toLowerCase();
    if (CODE.has(ext)) return 'file-code';
    if (TEXT.has(ext)) return 'file-text';
    return 'file';
  }
</script>

<script lang="ts">
  // One folder or file of the file explorer's tree. Folders load their
  // entries when first expanded.
  import { api, errorMessage, type FileEntry } from './api';
  import FileTreeNode from './FileTreeNode.svelte';
  import Icon from './Icon.svelte';

  let {
    root,
    path,
    name,
    kind,
    depth,
    selected,
    onopen,
    // No fallback: a parent may bind it to a map entry that is still undefined,
    // and Svelte refuses `bind:` to undefined when the prop has a fallback.
    expanded = $bindable(),
    label,
  }: {
    root: string;
    /** Relative to the root; '' for the root itself. */
    path: string;
    name: string;
    kind: 'dir' | 'file';
    depth: number;
    /** `root\npath` of the open file. */
    selected: string | null;
    onopen: (root: string, path: string) => void;
    expanded?: boolean;
    /** Shown instead of `name`, for roots. */
    label?: string;
  } = $props();

  let entries = $state<FileEntry[] | null>(null);
  let truncated = $state(false);
  let loading = $state(false);
  let error = $state('');
  /** The load has taken long enough to say so. */
  let slow = $state(false);

  async function load() {
    loading = true;
    error = '';
    slow = false;
    const timer = setTimeout(() => (slow = true), 3000);
    try {
      const listing = await api.listDir(root, path);
      entries = listing.entries;
      truncated = listing.truncated;
    } catch (e) {
      error = errorMessage(e);
    } finally {
      clearTimeout(timer);
      loading = false;
    }
  }

  // Load when expanded, including roots that start expanded.
  $effect(() => {
    if (expanded && entries === null && !loading && !error) load();
  });

  function click() {
    if (kind === 'dir') {
      expanded = !expanded;
      // Re-read a folder each time it opens, so new files show.
      if (expanded && entries !== null) load();
    } else {
      onopen(root, path);
    }
  }

  const child = (n: string) => (path ? `${path}/${n}` : n);
  const isSelected = $derived(kind === 'file' && selected === `${root}\n${path}`);
</script>

<li>
  <button
    type="button"
    class="node"
    class:selected={isSelected}
    class:root={depth === 0}
    style:padding-left="{6 + depth * 14}px"
    title={path || label}
    aria-expanded={kind === 'dir' ? !!expanded : undefined}
    onclick={click}
  >
    {#if kind === 'dir'}
      <span class="chev"><Icon name={expanded ? 'chevron-down' : 'chevron-right'} size={12} /></span>
      <Icon name="folder" size={15} />
    {:else}
      <span class="chev"></span>
      <Icon name={fileIcon(name)} size={15} />
    {/if}
    <span class="name">{label ?? name}</span>
  </button>
  {#if kind === 'dir' && expanded}
    <ul>
      {#if error}
        <li class="note danger" style:padding-left="{26 + (depth + 1) * 14}px">
          <span class="msg" title={error}>{error}</span>
          <button type="button" class="ghost small" onclick={load}>Retry</button>
        </li>
      {:else if entries === null}
        <li class="note" style:padding-left="{26 + (depth + 1) * 14}px">
          <span class="spinner"></span>{slow ? 'Still loading…' : 'Loading…'}
        </li>
      {:else}
        {#each entries as e (e.name)}
          <FileTreeNode
            {root}
            path={child(e.name)}
            name={e.name}
            kind={e.kind}
            depth={depth + 1}
            {selected}
            {onopen}
          />
        {:else}
          <li class="note" style:padding-left="{26 + (depth + 1) * 14}px">Empty</li>
        {/each}
        {#if truncated}
          <li class="note" style:padding-left="{26 + (depth + 1) * 14}px">
            Only the first 5,000 entries are shown
          </li>
        {/if}
      {/if}
    </ul>
  {/if}
</li>

<style>
  ul {
    list-style: none;
    margin: 0;
    padding: 0;
  }

  .node {
    display: flex;
    align-items: center;
    gap: 5px;
    width: 100%;
    height: 26px;
    padding-right: 8px;
    border: 0;
    border-radius: var(--r-sm);
    background: none;
    color: var(--ink-2);
    font: inherit;
    font-size: var(--fs-base);
    text-align: left;
    cursor: default;
  }

  .node:hover {
    background: var(--chrome-hover);
    color: var(--ink);
  }

  .node.selected {
    background: var(--accent-soft);
    color: var(--ink);
  }

  .node.root {
    color: var(--ink);
    font-weight: 550;
  }

  .chev {
    display: inline-flex;
    width: 12px;
    flex: none;
    color: var(--ink-3);
  }

  .name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .note {
    height: 24px;
    display: flex;
    align-items: center;
    color: var(--ink-3);
    font-size: var(--fs-sm);
  }

  .note {
    gap: 6px;
    padding-right: 8px;
  }

  .note.danger {
    color: var(--danger);
    height: auto;
    min-height: 24px;
  }

  .note .msg {
    flex: 1;
    min-width: 0;
  }
</style>
