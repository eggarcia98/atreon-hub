// CodeMirror 6 for the file explorer: one editor whose document, language
// and read-only state change with the open file. Language support loads on
// first use, so files that need none do not pay for it.

import { basicSetup } from 'codemirror';
import { indentWithTab } from '@codemirror/commands';
import { StreamLanguage } from '@codemirror/language';
import { Compartment, EditorState, type Extension } from '@codemirror/state';
import { EditorView, keymap } from '@codemirror/view';

type Loader = () => Promise<Extension>;

const LANGUAGES: Record<string, Loader> = {
  js: async () => (await import('@codemirror/lang-javascript')).javascript(),
  jsx: async () => (await import('@codemirror/lang-javascript')).javascript({ jsx: true }),
  ts: async () => (await import('@codemirror/lang-javascript')).javascript({ typescript: true }),
  tsx: async () =>
    (await import('@codemirror/lang-javascript')).javascript({ typescript: true, jsx: true }),
  rs: async () => (await import('@codemirror/lang-rust')).rust(),
  html: async () => (await import('@codemirror/lang-html')).html(),
  // Close enough for Svelte and Vue components.
  svelte: async () => (await import('@codemirror/lang-html')).html(),
  vue: async () => (await import('@codemirror/lang-html')).html(),
  css: async () => (await import('@codemirror/lang-css')).css(),
  json: async () => (await import('@codemirror/lang-json')).json(),
  md: async () => (await import('@codemirror/lang-markdown')).markdown(),
  py: async () => (await import('@codemirror/lang-python')).python(),
  yaml: async () => (await import('@codemirror/lang-yaml')).yaml(),
  toml: async () => StreamLanguage.define((await import('@codemirror/legacy-modes/mode/toml')).toml),
};
const ALIASES: Record<string, string> = {
  mjs: 'js',
  cjs: 'js',
  mts: 'ts',
  cts: 'ts',
  htm: 'html',
  markdown: 'md',
  mdx: 'md',
  jsonc: 'json',
  json5: 'json',
  yml: 'yaml',
  pyi: 'py',
  lock: 'toml',
};

/** Language support for a key from {@link languageOf}; none when it fails to load. */
export async function loadLanguage(key: string | null): Promise<Extension> {
  if (!key) return [];
  try {
    return await LANGUAGES[key]();
  } catch {
    return [];
  }
}

/** The language key of a file name, if it has one. */
export function languageOf(name: string): string | null {
  const lower = name.toLowerCase();
  if (lower === 'cargo.lock') return 'toml';
  const dot = lower.lastIndexOf('.');
  if (dot < 0) return null;
  const ext = lower.slice(dot + 1);
  const key = ALIASES[ext] ?? ext;
  return key in LANGUAGES ? key : null;
}

export const theme = EditorView.theme({
  '&': {
    height: '100%',
    fontSize: 'var(--fs-base)',
    backgroundColor: 'var(--surface)',
    color: 'var(--ink)',
  },
  '&.cm-focused': { outline: 'none' },
  '.cm-scroller': { fontFamily: 'var(--font-mono)', lineHeight: '1.6' },
  '.cm-content': { padding: '10px 0' },
  '.cm-gutters': {
    backgroundColor: 'var(--surface)',
    color: 'var(--ink-3)',
    borderRight: '1px solid var(--line)',
  },
  '.cm-activeLine': { backgroundColor: 'var(--sunken)' },
  '.cm-activeLineGutter': { backgroundColor: 'var(--sunken)', color: 'var(--ink-2)' },
  '.cm-selectionBackground, &.cm-focused .cm-selectionBackground, ::selection': {
    backgroundColor: 'var(--accent-soft) !important',
  },
  '.cm-cursor': { borderLeftColor: 'var(--ink)' },
  '.cm-panels': { backgroundColor: 'var(--chrome)', color: 'var(--ink)' },
  '.cm-panels-bottom': { borderTop: '1px solid var(--line)' },
  '.cm-tooltip': {
    border: '1px solid var(--line)',
    backgroundColor: 'var(--surface)',
    borderRadius: 'var(--r-sm)',
  },
});

export type CodeEditor = {
  /** Shows a new document; `language` comes from {@link languageOf}. */
  load(text: string, language: string | null, readOnly: boolean): Promise<void>;
  text(): string;
  setReadOnly(readOnly: boolean): void;
  focus(): void;
  destroy(): void;
};

export function createEditor(
  parent: HTMLElement,
  onchange: (text: string) => void,
  onsave: () => void,
): CodeEditor {
  const readOnly = new Compartment();
  let loading = 0;

  const readOnlyExt = (on: boolean): Extension =>
    on ? [EditorState.readOnly.of(true), EditorView.editable.of(false)] : [];

  // A fresh state per file, so undo never crosses into another file.
  const stateFor = (doc: string, lang: Extension, ro: boolean) =>
    EditorState.create({
      doc,
      extensions: [
        basicSetup,
        keymap.of([
          indentWithTab,
          {
            key: 'Mod-s',
            preventDefault: true,
            run: () => {
              onsave();
              return true;
            },
          },
        ]),
        theme,
        lang,
        readOnly.of(readOnlyExt(ro)),
        EditorView.updateListener.of((u) => {
          if (u.docChanged) onchange(u.state.doc.toString());
        }),
      ],
    });

  const view = new EditorView({ parent, state: stateFor('', [], true) });

  return {
    async load(text, lang, ro) {
      const ticket = ++loading;
      let ext: Extension = [];
      if (lang) {
        try {
          ext = await LANGUAGES[lang]();
        } catch {
          // No highlighting is better than no file.
        }
      }
      if (ticket === loading) view.setState(stateFor(text, ext, ro));
    },
    text: () => view.state.doc.toString(),
    setReadOnly(ro) {
      view.dispatch({ effects: readOnly.reconfigure(readOnlyExt(ro)) });
    },
    focus: () => view.focus(),
    destroy: () => view.destroy(),
  };
}
