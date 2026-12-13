<script lang="ts" module>
  import type { IconName } from '../lib/Icon.svelte';

  // The open file and the folder outlive the view, so unsaved edits and
  // the place survive a visit to another page.
  type OpenFile = {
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

  const doc = $state({
    file: null as OpenFile | null,
    folder: null as string | null,
  });

  const CODE = new Set([
    'js', 'mjs', 'cjs', 'jsx', 'ts', 'mts', 'cts', 'tsx', 'rs', 'html', 'htm', 'css', 'json',
    'jsonc', 'py', 'yaml', 'yml', 'toml', 'svelte', 'vue', 'sh', 'go', 'java', 'c', 'h', 'cpp',
    'sql', 'xml',
  ]);
  const TEXT = new Set(['md', 'markdown', 'mdx', 'txt', 'rst', 'log']);

  function fileIcon(name: string): IconName {
    const dot = name.lastIndexOf('.');
    const ext = dot < 0 ? '' : name.slice(dot + 1).toLowerCase();
    if (CODE.has(ext)) return 'file-code';
    if (TEXT.has(ext)) return 'file-text';
    return 'file';
  }

  // Saved only when the operator picks a view; list is the default.
  const VIEW_KEY = 'atreon.files.view-mode';
  const WIDTH_KEY = 'atreon.files.width';
</script>

<script lang="ts">
  // Files: a folder browser over the instance's own areas (rooms and the
  // agents' configuration), with an address bar, list and icon views, and
  // an editor beside it. The server decides what may be shown or edited.
  import { ask } from '../lib/confirm.svelte';
  import MarkdownIt from 'markdown-it';
  import { onDestroy, onMount, tick } from 'svelte';
  import {
    ApiError,
    api,
    downloadFile,
    errorMessage,
    uploadFile,
    type FileEntry,
    type FileSearch,
    type FilePlaces,
    type Folder,
  } from '../lib/api';
  import { createEditor, languageOf, type CodeEditor } from '../lib/codeEditor';
  import Icon from '../lib/Icon.svelte';
  import { ui } from '../lib/router.svelte';
  import { trackUnsaved } from '../lib/update.svelte';

  let places = $state<FilePlaces | null>(null);
  let folder = $state<Folder | null>(null);
  let address = $state('');
  let loading = $state(false);
  let slow = $state(false);
  let folderError = $state('');
  /** The selected file or folder, as an absolute path. */
  let selected = $state<string | null>(null);
  let view = $state<'list' | 'grid'>(localStorage.getItem(VIEW_KEY) === 'grid' ? 'grid' : 'list');
  let width = $state(Number(localStorage.getItem(WIDTH_KEY)) || 420);
  let resizing = $state(false);
  let layout = $state<HTMLDivElement>();

  // Transfers between this computer and the server.
  let dragging = $state(false);
  let upload = $state<{
    name: string;
    index: number;
    count: number;
    fraction: number;
    /** Bytes of this file, of the files already sent, and of all of them. */
    size: number;
    sent: number;
    total: number;
  } | null>(null);
  /** Reading a dropped folder, before the upload starts. */
  let preparing = $state(false);
  let dragDepth = 0;
  let notice = $state('');
  let downloading = $state(false);

  // Search under the open folder.
  let query = $state('');
  let results = $state<FileSearch | null>(null);
  let searching = $state(false);
  let searchTimer = 0;

  let editorError = $state('');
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
  const atHome = $derived(!!places && folder?.path === places.home);

  function setView(v: 'list' | 'grid') {
    view = v;
    localStorage.setItem(VIEW_KEY, v);
  }

  const join = (dir: string, name: string) => (dir.endsWith('/') ? dir + name : `${dir}/${name}`);

  async function go(path: string) {
    const target = path.trim();
    if (!target) return;
    loading = true;
    slow = false;
    folderError = '';
    const timer = setTimeout(() => (slow = true), 3000);
    try {
      const got = await api.listDir(target);
      folder = got;
      doc.folder = got.path;
      address = got.path;
      selected = null;
      clearSearch();
    } catch (e) {
      folderError = errorMessage(e);
      // Keep the folder on screen and the typed address, to fix it.
    } finally {
      clearTimeout(timer);
      loading = false;
    }
  }

  const home = () => places && go(places.home);
  /** Back to the folder that contains this one. */
  const up = () => folder?.parent && go(folder.parent);
  const refresh = () => folder && go(folder.path);

  function entryPath(e: FileEntry): string {
    return e.target ?? join(folder!.path, e.name);
  }

  function activate(e: FileEntry) {
    if (e.kind === 'dir') go(entryPath(e));
    else open(entryPath(e));
  }

  function select(e: FileEntry) {
    selected = entryPath(e);
    if (e.kind === 'file') open(entryPath(e));
  }

  // Home and the list of rooms are listings, not folders: nothing there can
  // be downloaded, and search only filters what is shown.
  const isListing = (path: string | undefined) =>
    !!places && (path === places.home || path === places.rooms);
  const downloadTarget = $derived(selected ?? folder?.path ?? null);
  const canDownload = $derived(!!downloadTarget && !isListing(downloadTarget) && !downloading);
  const canUpload = $derived(!!folder?.writable && !upload);

  type Upload = { file: File; name: string };

  /** Sends files to the open folder, one after another. */
  async function sendFiles(files: Upload[]) {
    if (!folder || !folder.writable || files.length === 0) return;
    const dir = folder.path;
    folderError = '';
    notice = '';
    let done = 0;
    // Asked once per upload: replace existing files, or keep them.
    let replace: boolean | null = null;
    const total = files.reduce((n, f) => n + f.file.size, 0);
    let sent = 0;
    try {
      for (const [index, f] of files.entries()) {
        upload = { name: f.name, index, count: files.length, fraction: 0, size: f.file.size, sent, total };
        const progress = (fraction: number) => upload && (upload.fraction = fraction);
        try {
          await uploadFile(dir, f.name, f.file, false, progress);
        } catch (e) {
          if (!(e instanceof ApiError && e.code === 'file_exists')) throw e;
          replace ??= await ask(
            files.length === 1
              ? `${f.name} already exists in this folder. Replace it?`
              : `${f.name} already exists. Replace the files that already exist? Keep leaves them and uploads only the new ones.`,
            { confirmLabel: 'Replace', cancelLabel: files.length === 1 ? 'Cancel' : 'Keep', danger: true },
          );
          if (!replace) continue;
          await uploadFile(dir, f.name, f.file, true, progress);
          if (file?.path === join(dir, f.name)) open(file.path, true);
        }
        sent += f.file.size;
        done++;
      }
      const skipped = files.length - done;
      notice = `Uploaded ${done} file${done === 1 ? '' : 's'} to ${dir.split('/').pop()}${skipped ? `; kept ${skipped} existing` : ''}.`;
    } catch (e) {
      folderError = `Upload of ${upload?.name} failed: ${errorMessage(e)}`;
    } finally {
      upload = null;
      if (folder?.path === dir) await go(dir);
    }
  }

  /** Every file under a dropped entry, with its path from the drop. */
  async function filesOf(entry: FileSystemEntry, base = ''): Promise<Upload[]> {
    const name = base + entry.name;
    if (entry.isFile) {
      const f = await new Promise<File>((ok, fail) => (entry as FileSystemFileEntry).file(ok, fail));
      return [{ file: f, name }];
    }
    const reader = (entry as FileSystemDirectoryEntry).createReader();
    const out: Upload[] = [];
    // readEntries returns the children in batches, then an empty one.
    for (;;) {
      const batch = await new Promise<FileSystemEntry[]>((ok, fail) => reader.readEntries(ok, fail));
      if (batch.length === 0) break;
      for (const child of batch) out.push(...(await filesOf(child, `${name}/`)));
    }
    return out;
  }

  const hasFiles = (e: DragEvent) => Array.from(e.dataTransfer?.types ?? []).includes('Files');

  /** Why the open folder cannot take files, or '' when it can. */
  const uploadBlocked = $derived(
    !folder
      ? 'Open a folder first.'
      : !folder.writable
        ? `${folder.path.split('/').pop() || 'This folder'} is read-only here. Open a worktree folder (rooms › a room › a repository) to upload.`
        : upload || preparing
          ? 'Wait for the current upload to finish.'
          : '',
  );

  // The folder pane takes drops. Entering and leaving its children is
  // counted to avoid flicker.
  function dragEnter(e: DragEvent) {
    if (!hasFiles(e)) return;
    e.preventDefault();
    dragDepth++;
    dragging = true;
  }

  function dragOver(e: DragEvent) {
    if (!hasFiles(e)) return;
    e.preventDefault();
    if (e.dataTransfer) e.dataTransfer.dropEffect = 'copy';
  }

  function refuseDrop(e: DragEvent) {
    if (!hasFiles(e)) return;
    e.preventDefault();
    if (e.dataTransfer) e.dataTransfer.dropEffect = 'none';
  }

  function dragLeave(e: DragEvent) {
    if (!hasFiles(e)) return;
    dragDepth = Math.max(0, dragDepth - 1);
    if (dragDepth === 0) dragging = false;
  }

  function drop(e: DragEvent) {
    if (!hasFiles(e)) return;
    e.preventDefault();
    dragDepth = 0;
    dragging = false;
    notice = '';
    if (uploadBlocked) {
      folderError = `Not uploaded: ${uploadBlocked}`;
      return;
    }
    // The entries must be taken now: the drop's data is gone after it.
    const entries: FileSystemEntry[] = [];
    const plain: Upload[] = [];
    for (const item of Array.from(e.dataTransfer?.items ?? [])) {
      if (item.kind !== 'file') continue;
      const entry = item.webkitGetAsEntry?.();
      const f = item.getAsFile();
      if (entry) entries.push(entry);
      else if (f) plain.push({ file: f, name: f.name });
    }
    // Without entries (an older browser), use the plain file list.
    if (entries.length === 0 && plain.length === 0) {
      for (const f of Array.from(e.dataTransfer?.files ?? [])) plain.push({ file: f, name: f.name });
    }
    preparing = true;
    folderError = '';
    Promise.all(entries.map((entry) => filesOf(entry)))
      .then((found) => {
        preparing = false;
        const all = [...plain, ...found.flat()];
        if (all.length === 0) {
          folderError = 'Nothing to upload: the dropped folders are empty.';
          return;
        }
        return sendFiles(all);
      })
      .catch((err) => {
        preparing = false;
        folderError = `The dropped files could not be read: ${errorMessage(err)}`;
      });
  }

  // Search: under the open folder, as you type. In Home and the rooms list
  // it filters what is shown.
  function clearSearch() {
    clearTimeout(searchTimer);
    query = '';
    results = null;
    searching = false;
  }

  function onSearch() {
    clearTimeout(searchTimer);
    const q = query.trim();
    if (!q || !folder || isListing(folder.path)) {
      results = null;
      searching = false;
      return;
    }
    searching = true;
    const dir = folder.path;
    searchTimer = window.setTimeout(async () => {
      try {
        const got = await api.searchFiles(dir, q);
        if (query.trim() === q && folder?.path === dir) results = got;
      } catch (e) {
        folderError = errorMessage(e);
      } finally {
        if (query.trim() === q) searching = false;
      }
    }, 250);
  }

  const shownEntries = $derived.by(() => {
    if (!folder) return [];
    const q = query.trim().toLowerCase();
    if (!q || !isListing(folder.path)) return folder.entries;
    return folder.entries.filter((e) => (e.label ?? e.name).toLowerCase().includes(q));
  });
  const searchActive = $derived(!!query.trim() && !!folder && !isListing(folder.path));

  /** Where a hit is, relative to the open folder. */
  function hitDir(path: string): string {
    const base = folder ? join(folder.path, '') : '';
    const rel = path.startsWith(base) ? path.slice(base.length) : path;
    const cut = rel.lastIndexOf('/');
    return cut < 0 ? '' : rel.slice(0, cut);
  }

  function pickHit(h: FileSearch['hits'][number]) {
    selected = h.path;
    if (h.kind === 'file') open(h.path);
  }

  function openHit(h: FileSearch['hits'][number]) {
    if (h.kind === 'dir') go(h.path);
    else open(h.path);
  }

  async function download(path: string) {
    downloading = true;
    folderError = '';
    try {
      await downloadFile(path);
    } catch (e) {
      folderError = `Download failed: ${errorMessage(e)}`;
    } finally {
      downloading = false;
    }
  }

  function onAddressKey(e: KeyboardEvent) {
    if (e.key === 'Enter') {
      e.preventDefault();
      go(address);
    } else if (e.key === 'Escape' && folder) {
      address = folder.path;
    }
  }

  // Resizing the browser and the editor, along the x axis: one update per
  // frame, no text selection while dragging, and the width saved at the end.
  function startResize(e: PointerEvent) {
    e.preventDefault();
    const handle = e.currentTarget as HTMLElement;
    handle.setPointerCapture(e.pointerId);
    const left = layout?.getBoundingClientRect().left ?? 0;
    const total = layout?.clientWidth ?? 1200;
    resizing = true;
    let frame = 0;
    let x = e.clientX;
    const move = (m: PointerEvent) => {
      x = m.clientX;
      if (frame) return;
      frame = requestAnimationFrame(() => {
        frame = 0;
        width = Math.min(Math.max(x - left, 220), total - 320);
      });
    };
    const stop = () => {
      cancelAnimationFrame(frame);
      resizing = false;
      localStorage.setItem(WIDTH_KEY, String(Math.round(width)));
      handle.removeEventListener('pointermove', move);
      handle.removeEventListener('pointerup', stop);
      handle.removeEventListener('pointercancel', stop);
    };
    handle.addEventListener('pointermove', move);
    handle.addEventListener('pointerup', stop);
    handle.addEventListener('pointercancel', stop);
  }

  function resizeKey(e: KeyboardEvent) {
    if (e.key === 'ArrowLeft') width = Math.max(width - 24, 220);
    else if (e.key === 'ArrowRight') width = width + 24;
    else return;
    localStorage.setItem(WIDTH_KEY, String(Math.round(width)));
  }

  async function confirmDiscard(): Promise<boolean> {
    return (
      !dirty ||
      ask(`Discard unsaved changes to ${file?.name}?`, { confirmLabel: 'Discard', danger: true })
    );
  }

  async function open(path: string, force = false) {
    if (!force && file && file.path === path) return;
    if (!force && !(await confirmDiscard())) return;
    opening = true;
    fileError = '';
    conflict = false;
    try {
      const got = await api.readFile(path);
      const name = path.split('/').pop() ?? path;
      const text = got.content ?? '';
      doc.file = {
        path,
        name,
        kind: got.kind,
        size: got.size,
        writable: got.writable,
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
      const done = await api.writeFile(f.path, f.version, text);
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

  async function reload() {
    if (!file) return;
    if (!conflict && !(await confirmDiscard())) return;
    open(file.path, true);
  }

  function onkeydown(e: KeyboardEvent) {
    // Ctrl/Cmd+S outside the editor (for example after clicking the header).
    if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 's' && file) {
      e.preventDefault();
      save();
    }
    // Alt+Left or Alt+Up goes back to the containing folder.
    if (e.altKey && (e.key === 'ArrowLeft' || e.key === 'ArrowUp') && folder?.parent) {
      e.preventDefault();
      up();
    }
  }

  // An upgrade waits for these edits instead of reloading over them.
  onMount(() => trackUnsaved(() => dirty));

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

  onMount(async () => {
    // The browser does not depend on the editor: a broken editor must not
    // leave the folder loading forever.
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
    const reveal = ui.revealPath;
    ui.revealPath = null;
    try {
      places = await api.filePlaces();
    } catch (e) {
      folderError = errorMessage(e);
    }
    const start = reveal ?? doc.folder ?? places?.home;
    if (start) await go(start);
    await show();
  });

  onDestroy(() => editor?.destroy());
</script>

<svelte:window {onkeydown} {onbeforeunload} />

<div class="files" class:resizing bind:this={layout} style:--browser="{width}px">
  <!-- Dropping files or folders from the computer on the folder pane uploads
       them to the open folder. -->
  <section
    class="browser"
    aria-label="Folder"
    ondragenter={dragEnter}
    ondragover={dragOver}
    ondragleave={dragLeave}
    ondrop={drop}
  >
    {#if dragging}
      <div class="drop" class:blocked={!!uploadBlocked} aria-hidden="true">
        <Icon name={uploadBlocked ? 'lock' : 'download'} size={22} />
        <strong>{uploadBlocked ? 'Cannot upload here' : `Drop to upload to ${folder?.path.split('/').pop()}`}</strong>
        <span>{uploadBlocked || 'Files and folders keep their names and structure.'}</span>
      </div>
    {/if}
    <div class="toolbar">
      <button class="icon" title="Back to the containing folder (Alt+Left)" aria-label="Back to the containing folder" disabled={!folder?.parent} onclick={up}>
        <Icon name="arrow-left" size={15} />
      </button>
      <button class="icon" title="Home" aria-label="Home" disabled={!places || atHome} onclick={home}>
        <Icon name="home" size={15} />
      </button>
      <input
        class="address mono"
        bind:value={address}
        onkeydown={onAddressKey}
        onfocus={(e) => (e.currentTarget as HTMLInputElement).select()}
        spellcheck="false"
        autocomplete="off"
        aria-label="Folder path"
        placeholder="Paste a folder path and press Enter"
      />
      <div class="seg" role="group" aria-label="View">
        <button class="icon" class:on={view === 'list'} aria-pressed={view === 'list'} title="List" aria-label="List" onclick={() => setView('list')}>
          <Icon name="list" size={14} />
        </button>
        <button class="icon" class:on={view === 'grid'} aria-pressed={view === 'grid'} title="Icons" aria-label="Icons" onclick={() => setView('grid')}>
          <Icon name="grid" size={14} />
        </button>
      </div>
      <button
        class="icon"
        title={canDownload ? `Download ${downloadTarget?.split('/').pop()}${selected ? '' : ' (this folder)'}; folders come as ZIP` : 'Open a room or a folder inside one to download it'}
        aria-label="Download"
        disabled={!canDownload}
        onclick={() => downloadTarget && download(downloadTarget)}
      >
        <Icon name="download" size={15} />
      </button>
      <button class="icon" title="Refresh" aria-label="Refresh" disabled={!folder || loading} onclick={refresh}>
        <Icon name="refresh" size={14} />
      </button>
    </div>

    {#if preparing}
      <div class="banner info"><span class="spinner"></span><span>Reading the dropped files…</span></div>
    {:else if upload}
      <!-- Overall progress, by bytes; one file at a time is sent. -->
      {@const done = upload.total ? (upload.sent + upload.fraction * upload.size) / upload.total : upload.fraction}
      <div class="banner info progress" role="status">
        <span class="spinner"></span>
        <span class="what">
          Uploading {upload.count > 1 ? `${upload.index + 1} of ${upload.count}: ` : ''}<span class="mono">{upload.name}</span>
        </span>
        <span class="pct">{Math.round(done * 100)}%</span>
        <span class="bar" style:--done="{done * 100}%"></span>
      </div>
    {:else if notice}
      <div class="banner ok"><Icon name="check-circle" size={14} /><span>{notice}</span></div>
    {/if}
    {#if folderError}
      <div class="banner bad">
        <Icon name="alert-circle" size={14} /><span>{folderError}</span>
        {#if !folder && places}<button class="small" onclick={home}>Go home</button>{/if}
      </div>
    {/if}

    <div
      class="entries"
      class:grid={view === 'grid'}
      class:dropping={dragging}
      aria-busy={loading}
      role="list"
    >
      {#if loading && !folder}
        <p class="empty"><span class="spinner"></span>{slow ? 'Still loading…' : 'Loading…'}</p>
      {:else if folder && searchActive}
        {#if results}
          {#each results.hits as h (h.path)}
            <button
              type="button"
              class="entry"
              class:selected={selected === h.path || file?.path === h.path}
              title={h.path}
              onclick={() => pickHit(h)}
              ondblclick={() => h.kind === 'dir' && openHit(h)}
              onkeydown={(k) => k.key === 'Enter' && openHit(h)}
            >
              <span class="ico" class:dir={h.kind === 'dir'}>
                <Icon name={h.kind === 'dir' ? 'folder' : fileIcon(h.name)} size={view === 'grid' ? 32 : 15} />
              </span>
              <span class="name">{h.name}{#if view === 'list' && hitDir(h.path)}<span class="in">{hitDir(h.path)}</span>{/if}</span>
              {#if view === 'list'}<span class="size">{h.size !== null ? size(h.size) : ''}</span>{/if}
            </button>
          {:else}
            <p class="empty">{searching ? 'Searching…' : 'Nothing found in this folder.'}</p>
          {/each}
          {#if results.truncated}<p class="empty">Only the first results are shown; type more of the name.</p>{/if}
        {:else}
          <p class="empty"><span class="spinner"></span>Searching…</p>
        {/if}
      {:else if folder}
        {#if loading && slow}<p class="empty"><span class="spinner"></span>Still loading…</p>{/if}
        {#if view === 'list'}
          <div class="row head" aria-hidden="true"><span>Name</span><span class="size">Size</span></div>
        {/if}
        {#each shownEntries as e (e.name)}
          <button
            type="button"
            class="entry"
            class:selected={selected === entryPath(e) || (e.kind === 'file' && file?.path === entryPath(e))}
            title={e.label ? `${e.label}\n${entryPath(e)}` : entryPath(e)}
            onclick={() => select(e)}
            ondblclick={() => e.kind === 'dir' && activate(e)}
            onkeydown={(k) => k.key === 'Enter' && activate(e)}
          >
            <span class="ico" class:dir={e.kind === 'dir'}>
              <Icon name={e.kind === 'dir' ? 'folder' : fileIcon(e.name)} size={view === 'grid' ? 32 : 15} />
              {#if e.link}<span class="badge-link"><Icon name="link" size={10} /></span>{/if}
            </span>
            <span class="name">{e.label ?? e.name}</span>
            {#if view === 'list'}<span class="size">{e.size !== null ? size(e.size) : ''}</span>{/if}
          </button>
        {:else}
          <p class="empty">{query.trim() ? 'Nothing matches.' : 'This folder is empty.'}</p>
        {/each}
        {#if folder.truncated}<p class="empty">Only the first 5,000 entries are shown.</p>{/if}
      {/if}
    </div>

    {#if folder}
      <div class="search">
        <Icon name="search" size={13} />
        <input
          type="search"
          bind:value={query}
          oninput={onSearch}
          onkeydown={(k) => k.key === 'Escape' && clearSearch()}
          spellcheck="false"
          autocomplete="off"
          aria-label="Search in this folder"
          placeholder="Search in {folder.path.split('/').pop() || '/'}"
        />
        {#if searching}<span class="spinner"></span>{/if}
      </div>
      <div class="status">
        {#if searchActive && results}
          <span>{results.hits.length}{results.truncated ? '+' : ''} found</span>
        {:else}
          <span>{shownEntries.length} item{shownEntries.length === 1 ? '' : 's'}</span>
        {/if}
        {#if !folder.writable}<span class="ro"><Icon name="lock" size={11} />Read-only</span>{/if}
      </div>
    {/if}
  </section>

  <!-- A focusable separator is the ARIA pattern for a resizable split. -->
  <!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
  <div
    class="splitter"
    role="separator"
    aria-orientation="vertical"
    aria-label="Resize the folder and the editor"
    aria-valuenow={Math.round(width)}
    tabindex="0"
    onpointerdown={startResize}
    onkeydown={resizeKey}
  ></div>

  <!-- The editor takes no files: a drop there is refused, so the browser
       does not open the file itself. -->
  <section class="pane" aria-label="Editor" ondragover={refuseDrop} ondrop={refuseDrop}>
    {#if file}
      <header>
        <Icon name={fileIcon(file.name)} size={15} />
        <div class="where" title={file.path}>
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
    grid-template-columns: min(var(--browser), calc(100% - 325px)) 5px minmax(0, 1fr);
    height: 100%;
    min-height: 0;
  }

  /* Phone: no redesign, only stacked: the folder on top, the file under it. */
  :global(html.phone) {
    .files {
      grid-template-columns: minmax(0, 1fr);
      grid-template-rows: minmax(0, 45%) minmax(0, 1fr);
    }

    .splitter {
      display: none;
    }

    .browser {
      border-bottom: 1px solid var(--line);
    }
  }

  .browser {
    position: relative;
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
    background: var(--chrome);
  }

  .toolbar {
    display: flex;
    align-items: center;
    gap: 4px;
    height: 40px;
    padding: 0 6px;
    border-bottom: 1px solid var(--line);
  }

  .address {
    flex: 1;
    min-width: 60px;
    height: 28px;
    padding: 0 8px;
    font-size: var(--fs-sm);
  }

  .seg {
    display: flex;
    border: 1px solid var(--line);
    border-radius: var(--r-sm);
  }

  .seg .icon {
    border-radius: 0;
  }

  button.on {
    background: var(--accent-soft);
    color: var(--accent);
  }

  .entries {
    flex: 1;
    overflow: auto;
    padding: 6px;
    align-content: start;
  }

  .entries.dropping {
    outline: 2px dashed var(--accent);
    outline-offset: -6px;
    background: var(--accent-soft);
  }

  .entries.grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(80px, 1fr));
    gap: 0;
  }

  .entries.grid .empty {
    grid-column: 1 / -1;
  }

  .entry {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 100%;
    min-width: 0;
    height: 28px;
    padding: 0 8px;
    border: 0;
    border-radius: var(--r-sm);
    background: none;
    box-shadow: none;
    color: var(--ink-2);
    font: inherit;
    font-size: var(--fs-base);
    text-align: left;
    cursor: default;
    user-select: none;
  }

  .entry:hover {
    background: var(--chrome-hover);
    color: var(--ink);
  }

  .entry.selected {
    background: var(--accent-soft);
    color: var(--ink);
  }

  .grid .entry {
    flex-direction: column;
    justify-content: flex-start;
    gap: 2px;
    height: auto;
    padding: 4px 2px;
    text-align: center;
  }

  .grid .entry .name {
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    white-space: normal;
    overflow-wrap: anywhere;
    font-size: var(--fs-sm);
    line-height: 1.25;
  }

  .ico {
    position: relative;
    display: inline-flex;
    flex: none;
    color: var(--ink-3);
  }

  .ico.dir {
    color: var(--accent);
  }

  .badge-link {
    position: absolute;
    right: -3px;
    bottom: -2px;
    display: inline-flex;
    padding: 1px;
    border-radius: 50%;
    background: var(--chrome);
    color: var(--ink-2);
  }

  .name {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .size {
    flex: none;
    width: 70px;
    color: var(--ink-3);
    font-size: var(--fs-sm);
    text-align: right;
    font-variant-numeric: tabular-nums;
  }

  .row.head {
    display: flex;
    gap: 8px;
    padding: 2px 8px 4px 31px;
    color: var(--ink-3);
    font-size: var(--fs-xs);
    font-weight: 600;
  }

  .row.head span:first-child {
    flex: 1;
  }

  .empty {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 10px 8px;
    color: var(--ink-3);
    font-size: var(--fs-sm);
  }

  .drop {
    position: absolute;
    inset: 8px;
    z-index: 5;
    display: grid;
    place-content: center;
    justify-items: center;
    gap: 6px;
    border: 2px dashed var(--accent);
    border-radius: var(--r-lg, 12px);
    background: color-mix(in oklch, var(--accent-soft) 88%, transparent);
    color: var(--accent);
    text-align: center;
    pointer-events: none;
  }

  .drop.blocked {
    border-color: var(--danger);
    background: color-mix(in oklch, var(--danger-soft) 92%, transparent);
    color: var(--danger);
  }

  .drop span {
    max-width: 360px;
    color: var(--ink-2);
    font-size: var(--fs-sm);
  }

  .banner.progress {
    position: relative;
    overflow: hidden;
  }

  .banner.progress .what {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .banner.progress .pct {
    flex: none;
    font-variant-numeric: tabular-nums;
  }

  .banner .bar {
    position: absolute;
    left: 0;
    bottom: 0;
    height: 3px;
    width: var(--done);
    flex: none;
    background: var(--accent);
    transition: width 120ms linear;
  }

  .search {
    display: flex;
    align-items: center;
    gap: 6px;
    height: 34px;
    padding: 0 8px 0 10px;
    border-top: 1px solid var(--line);
    color: var(--ink-3);
  }

  .search input {
    flex: 1;
    min-width: 0;
    height: 26px;
    padding: 0 8px;
    font-size: var(--fs-sm);
  }

  .name .in {
    margin-left: 8px;
    color: var(--ink-3);
    font-size: var(--fs-xs);
  }

  .status {
    display: flex;
    align-items: center;
    gap: 12px;
    height: 26px;
    padding: 0 10px;
    border-top: 1px solid var(--line);
    color: var(--ink-3);
    font-size: var(--fs-xs);
  }

  .status .ro {
    display: inline-flex;
    align-items: center;
    gap: 3px;
  }

  .files.resizing {
    cursor: col-resize;
    user-select: none;
  }

  /* The editor and its iframes must not take the pointer while dragging. */
  .files.resizing .pane {
    pointer-events: none;
  }

  .splitter {
    cursor: col-resize;
    background: var(--line);
    background-clip: content-box;
    padding: 0 2px;
    touch-action: none;
  }

  .splitter:hover,
  .splitter:focus-visible {
    background: var(--accent);
    background-clip: content-box;
    padding: 0 1px;
    outline: none;
  }

  .opening {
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

  .banner.info {
    color: var(--ink-2);
  }

  .banner.ok {
    color: var(--ok);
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
