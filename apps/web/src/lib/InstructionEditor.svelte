<script lang="ts">
  import { onMount, tick, untrack } from 'svelte';
  import { history, historyKeymap, defaultKeymap } from '@codemirror/commands';
  import { EditorState, Compartment } from '@codemirror/state';
  import { HighlightStyle, syntaxHighlighting } from '@codemirror/language';
  import { tags } from '@lezer/highlight';
  import { EditorView, keymap } from '@codemirror/view';
  import MarkdownIt from 'markdown-it';
  import { loadLanguage, theme } from './codeEditor';
  import { errorMessage } from './api';
  import { saveInstructions } from './settings.svelte';
  import AgentIcon from './AgentIcon.svelte';
  import Icon from './Icon.svelte';

  let { target, title, tools, saved, baseline, limit, draft, onclose }: {
    target: 'agent_instructions' | 'plan_skill';
    title: string;
    tools: readonly string[];
    saved?: string;
    baseline: string;
    limit: number;
    draft: string | null;
    onclose: (draft: string | null, saved?: boolean) => void;
  } = $props();

  const original = untrack(() => saved ?? baseline);
  let text = $state(untrack(() => draft ?? original));
  let dialog: HTMLDialogElement;
  let confirm: HTMLDialogElement;
  let host: HTMLDivElement;
  let keepEditing: HTMLButtonElement;
  let view: EditorView;
  let preview = $state(false);
  let saving = $state(false);
  let error = $state('');
  const dirty = $derived(text !== original);
  const bytes = $derived(new TextEncoder().encode(text).length);
  const validation = $derived(!text.trim() ? 'Enter instructions or restore the default.'
    : text.includes('\0') ? 'Remove the NUL character from the instructions.'
    : bytes > limit ? 'Shorten the instructions to fit the byte limit.' : '');

  // Render local text only. A preview must never fetch images or navigate out of the editor.
  const md = new MarkdownIt({ html: false }).disable(['image', 'link', 'autolink']);
  const rendered = $derived(preview ? md.render(text) : '');
  const editable = new Compartment();

  onMount(() => {
    dialog.showModal();
    const language = new Compartment();
    view = new EditorView({
      parent: host,
      doc: text,
      extensions: [
        history(),
        keymap.of([...defaultKeymap, ...historyKeymap]),
        theme,
        EditorView.lineWrapping,
        syntaxHighlighting(HighlightStyle.define([
          { tag: tags.heading1, fontWeight: '700', fontSize: '1.36em', letterSpacing: '-0.03em' },
          { tag: tags.heading2, fontWeight: '650', fontSize: '1.16em', color: 'var(--accent)' },
          { tag: tags.heading, fontWeight: '650', color: 'var(--ink)' },
          { tag: tags.strong, fontWeight: '700' },
          { tag: tags.emphasis, fontStyle: 'italic' },
          { tag: tags.monospace, color: 'var(--accent-hover)', backgroundColor: 'var(--accent-soft)' },
          { tag: tags.processingInstruction, color: 'var(--ink-3)' },
        ])),
        EditorView.contentAttributes.of({ 'aria-label': 'Instructions', spellcheck: 'false', autocapitalize: 'off' }),
        editable.of([]),
        language.of([]),
        EditorView.updateListener.of((update) => {
          if (update.docChanged) {
            text = update.state.doc.toString();
            error = '';
          }
        }),
      ],
    });
    // Keep the shortcuts and document available while the Markdown parser loads.
    let mounted = true;
    loadLanguage('md').then((extension) => {
      if (mounted) view.dispatch({ effects: language.reconfigure(extension) });
    });
    return () => {
      mounted = false;
      view.destroy();
      dialog.close();
    };
  });

  function close(draft: string | null = null, saved = false) {
    confirm.close();
    dialog.close();
    onclose(draft, saved);
  }

  function requestClose() {
    if (saving) return;
    if (!dirty) return close();
    confirm.showModal();
    keepEditing.focus();
  }

  async function save() {
    if (saving || !dirty || validation || confirm.open) return;
    saving = true;
    error = '';
    view.dispatch({
      effects: editable.reconfigure([EditorState.readOnly.of(true), EditorView.editable.of(false)]),
    });
    try {
      await saveInstructions(target, text);
      close(null, true);
    } catch (e) {
      error = errorMessage(e);
      view.dispatch({ effects: editable.reconfigure([]) });
    } finally {
      saving = false;
    }
  }

  function shortcut(event: KeyboardEvent) {
    if (event.key.toLowerCase() === 's' && (event.metaKey || event.ctrlKey)) {
      event.preventDefault();
      void save();
    }
  }

  // Keep selection and undo history when switching between Write and Preview.
  async function write() {
    preview = false;
    await tick();
    view.requestMeasure();
    view.focus();
  }

  function format(prefix: string, suffix = '') {
    const { state } = view;
    const { from, to } = state.selection.main;
    const start = suffix ? from : state.doc.lineAt(from).from;
    const content = state.sliceDoc(start, to);
    const insert = suffix ? prefix + content + suffix : content.replace(/^/gm, prefix);
    const anchor = start + prefix.length;
    view.dispatch({
      changes: { from: start, to, insert },
      selection: { anchor, head: start + insert.length - suffix.length },
      scrollIntoView: true,
    });
    view.focus();
  }

  function restore() {
    view.dispatch({
      changes: { from: 0, to: view.state.doc.length, insert: baseline },
      selection: { anchor: 0 },
      scrollIntoView: true,
    });
    if (preview) dialog.querySelector('.preview')?.scrollTo(0, 0);
  }
</script>

<svelte:window onbeforeunload={(event) => { if (dirty) event.preventDefault(); }} />

<dialog bind:this={dialog} aria-labelledby="instructions-title"
  oncancel={(event) => { event.preventDefault(); requestClose(); }}
  onkeydown={shortcut}>
  <header>
    <div class="title">
      {#each tools as tool}<AgentIcon {tool} size={19} />{/each}
      <h2 id="instructions-title">{title} instructions</h2>
    </div>
    <button class="icon" aria-label="Close editor" disabled={saving} onclick={requestClose}><Icon name="x" size={18} /></button>
  </header>
  <div class="toolbar">
    <div class="modes" role="group" aria-label="Markdown editor mode">
      <button aria-pressed={!preview} onclick={write}><Icon name="pencil" size={14} />Write</button>
      <button aria-pressed={preview} onclick={() => preview = true}><Icon name="eye" size={15} />Preview</button>
    </div>
    <div class="format" role="group" aria-label="Markdown formatting" inert={saving || preview} class:concealed={preview}>
      <button class="icon" title="Heading" aria-label="Heading" onclick={() => format('## ')}>H₂</button>
      <button class="icon" title="Bold" aria-label="Bold" onclick={() => format('**', '**')}><b>B</b></button>
      <button class="icon" title="Italic" aria-label="Italic" onclick={() => format('*', '*')}><i>I</i></button>
      <button class="icon" title="Bulleted list" aria-label="Bulleted list" onclick={() => format('- ')}><Icon name="list" /></button>
      <button class="icon" title="Inline code" aria-label="Inline code" onclick={() => format('`', '`')}>&lt;/&gt;</button>
    </div>
    <span class="language">Markdown</span>
  </div>
  <div class="workspace">
    <div bind:this={host} class="write" hidden={preview}></div>
    {#if preview}
      <!-- svelte-ignore a11y_no_noninteractive_tabindex (allow keyboard scrolling of long instructions) -->
      <div class="preview" role="region" aria-label="Markdown preview" tabindex="0">
        {#if text.trim()}{@html rendered}{:else}<p class="muted">Enter instructions in Write to see a preview.</p>{/if}
      </div>
    {/if}
  </div>
  <div class="status">
    {#if error || validation}
      <span class="problem" role="alert">{validation || error}</span>
    {:else if dirty && text === baseline}
      <span role="status">Save to restore the default instructions.</span>
    {:else if target === 'plan_skill'}
      <span><code>{'{atreon}'}</code> becomes the CLI path on save and startup. Keep the scripts check for automatic reviews.</span>
    {:else}
      <span>At launch, Atreon fills in <code>{'{room}'}</code> (folder),
        <code>{'{repositories}'}</code> (repository list) and <code>{'{atreon}'}</code> (CLI path).</span>
    {/if}
    <span class="counter" class:problem={bytes > limit}>{bytes.toLocaleString()} / {limit.toLocaleString()} bytes</span>
  </div>
  <footer>
    <button class="ghost restore" disabled={saving || text === baseline} onclick={restore}>
      <Icon name="refresh" size={14} />Restore default
    </button>
    <button disabled={saving} onclick={requestClose}>Cancel</button>
    <button class="primary" disabled={saving || !dirty || !!validation} onclick={save}>
      {saving ? 'Saving…' : 'Save instructions'}
    </button>
  </footer>
</dialog>

<dialog class="confirm" bind:this={confirm} aria-labelledby="draft-heading">
  <h2 id="draft-heading">Unsaved changes</h2>
  <p>Keep your draft in Settings to finish editing later. Leaving Settings clears the draft.</p>
  <footer>
    <button class="danger ghost" onclick={() => close()}>Discard changes</button>
    <button bind:this={keepEditing} onclick={() => confirm.close()}>Keep editing</button>
    <button class="primary" onclick={() => close(text)}>Keep draft</button>
  </footer>
</dialog>

<style>
  dialog {
    width: min(940px, 94vw);
    height: min(840px, 90dvh);
    margin: auto;
    max-width: none;
    max-height: none;
    padding: 0;
    border: 1px solid var(--line-strong);
    border-radius: var(--r-lg);
    box-shadow: var(--shadow-modal);
    color: var(--ink);
    background: var(--surface);
    overflow: hidden;
  }

  dialog[open] {
    display: flex;
    flex-direction: column;
  }

  dialog::backdrop {
    background: oklch(0.2 0.02 255 / 38%);
    backdrop-filter: blur(3px);
  }

  header, .title, .toolbar, .modes, .format, .status, footer {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-shrink: 0;
  }

  header {
    padding: 16px 20px;
    justify-content: space-between;
  }

  .title h2 {
    font-size: var(--fs-lg);
    margin-left: 4px;
    letter-spacing: -0.02em;
  }

  .toolbar {
    padding: 8px 20px;
    background: var(--sunken);
    border-block: 1px solid var(--line);
    flex-wrap: wrap;
    gap: 8px 16px;
  }

  .modes {
    border-radius: var(--r-md);
    background: var(--chrome);
    padding: 3px;
    gap: 2px;
  }

  .modes button {
    color: var(--ink-2);
    border-color: transparent;
    background: transparent;
    box-shadow: none;
  }

  .modes button[aria-pressed="true"] {
    background: var(--surface);
    box-shadow: var(--shadow-raise);
    border-color: var(--line);
    color: var(--accent);
  }

  .format {
    border-left: 1px solid var(--line-strong);
    padding-left: 12px;
    gap: 4px;
  }

  .concealed { visibility: hidden; }

  .format button {
    color: var(--ink-2);
    font-size: var(--fs-md);
    width: 32px;
  }

  .format i {
    font: italic 600 17px Georgia, serif;
  }

  .language {
    margin-left: auto;
    color: var(--ink-3);
    font-size: var(--fs-sm);
  }

  .workspace {
    flex: 1;
    min-height: 0;
    overflow: hidden;
  }

  .write, .preview {
    height: 100%;
  }

  .write :global(.cm-scroller) {
    overscroll-behavior: contain;
    font-size: var(--fs-md);
    line-height: 1.7;
  }

  .write :global(.cm-content) {
    max-width: 84ch;
    padding: 24px 0 48px;
    margin: 0 auto;
  }

  .write :global(.cm-line) {
    padding: 0 24px;
  }

  .preview {
    overflow: auto;
    overscroll-behavior: contain;
    color: var(--ink-2);
    font-size: 15px;
    line-height: 1.75;
    overflow-wrap: anywhere;
    padding: 24px max(24px, (100% - 76ch) / 2) 48px;
  }

  .preview :global(:is(h1, h2, h3, h4, h5, h6)) {
    color: var(--ink);
    margin: 1.4em 0 0.6em;
    line-height: 1.3;
    letter-spacing: -0.02em;
  }

  .preview :global(h1) { font-size: 1.6em; }
  .preview :global(h2) { font-size: 1.25em; }
  .preview :global(h3) { font-size: 1.1em; }
  .preview :global(p), .preview :global(li) { margin-bottom: 0.8em; }
  .preview :global(ol), .preview :global(ul) { padding-inline-start: 1.5em; }
  .preview :global(li::marker) { color: var(--accent); font-weight: 600; }
  .preview :global(code) { color: var(--ink); font-size: 0.88em; }
  .preview :global(pre) { padding: 12px; white-space: pre-wrap; background: var(--chrome); border-radius: var(--r-md); }
  .preview :global(blockquote) { border-left: 3px solid var(--accent-line); margin-left: 0; padding-left: 14px; }
  .preview :global(> :first-child) { margin-top: 0; }

  .status {
    font-size: var(--fs-sm);
    gap: 8px 16px;
    color: var(--ink-3);
    padding: 10px 20px;
    border-block: 1px solid var(--line);
    background: var(--sunken);
    overflow-wrap: anywhere;
    max-height: 20dvh;
    overflow: auto;
  }

  .counter {
    margin-left: auto;
    white-space: nowrap;
    font-variant-numeric: tabular-nums;
  }

  .problem { color: var(--danger); }

  footer {
    justify-content: flex-end;
    flex-wrap: wrap;
    padding: 14px 20px;
  }

  .restore { margin-right: auto; color: var(--ink-2); }

  .confirm {
    width: min(460px, 94vw);
    height: auto;
    max-height: 90dvh;
    padding: 20px;
    overflow: auto;
  }

  .confirm p { margin: 8px 0 20px; color: var(--ink-2); }
  .confirm footer { padding: 0; }

  :global(html.phone) {
    dialog:not(.confirm) {
      position: fixed;
      inset: var(--viewport-top, 0px) 0 auto;
      margin: 0;
      width: 100%;
      height: calc(100dvh - var(--keyboard, 0px) - var(--viewport-top, 0px));
      border: none;
      border-radius: 0;
    }

    header {
      padding: max(4px, env(safe-area-inset-top)) 8px 4px 14px;
    }

    .title { gap: 5px; }
    .title h2 { font-size: var(--fs-md); }
    .toolbar { padding: 4px 10px; gap: 4px; }
    .format { border: 0; padding: 0; gap: 0; }
    .format button.icon { min-width: 0; flex: 1; }
    .modes { flex: 1; }
    .modes button { flex: 1; padding: 0 5px; }
    .language { display: none; }
    .write :global(.cm-line) { padding: 0 14px; }
    .write :global(.cm-content) { padding-top: 14px; }
    .write :global(.cm-scroller) { font-size: 16px; }
    .preview { padding: 14px; }
    .status { padding: 8px 12px; flex-wrap: wrap; gap: 5px; }
    .counter { margin-left: 0; }
    footer { padding: 8px 10px max(8px, env(safe-area-inset-bottom)); gap: 4px; }
    footer button { padding: 0 7px; font-size: var(--fs-sm); }
    .restore :global(svg) { display: none; }
    .confirm footer { gap: 8px; }
    .confirm footer button { flex: 1 0 auto; }
  }
</style>
