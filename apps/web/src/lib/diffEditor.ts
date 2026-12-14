// Review editors for a room's Git changes, on CodeMirror 6.
//
// - `createDiff`: the earlier version beside the current file (side by side,
//   with an arrow per change that puts the earlier text back), or one editor
//   with the earlier text inline and Accept/Reject buttons per change. Only
//   the current file can be edited.
// - `createConflictEditor`: a file with merge conflict markers. Each
//   conflict block gets buttons to keep the current side, the incoming side
//   or both.

import { basicSetup } from 'codemirror';
import { indentWithTab } from '@codemirror/commands';
import { MergeView, unifiedMergeView } from '@codemirror/merge';
import { EditorState, RangeSetBuilder, StateField, type Extension } from '@codemirror/state';
import { Decoration, EditorView, keymap, WidgetType, type DecorationSet } from '@codemirror/view';
import { loadLanguage, theme } from './codeEditor';

export type ReviewEditor = {
  text(): string;
  focus(): void;
  destroy(): void;
};

type Common = {
  current: string;
  language: string | null;
  editable: boolean;
  onchange: (text: string) => void;
  onsave: () => void;
};

const readOnly = [EditorState.readOnly.of(true), EditorView.editable.of(false)];

function base(o: Common, lang: Extension): Extension {
  return [
    basicSetup,
    keymap.of([
      indentWithTab,
      {
        key: 'Mod-s',
        preventDefault: true,
        run: () => {
          o.onsave();
          return true;
        },
      },
    ]),
    theme,
    lang,
    o.editable ? [] : readOnly,
    EditorView.updateListener.of((u) => {
      if (u.docChanged) o.onchange(u.state.doc.toString());
    }),
  ];
}

const reviewTheme = EditorView.theme({
  '.cm-changedLine, &.cm-merge-b .cm-changedLine': { backgroundColor: 'var(--diff-add-soft)' },
  '&.cm-merge-a .cm-changedLine, .cm-deletedChunk': { backgroundColor: 'var(--diff-del-soft)' },
  '.cm-changedText, &.cm-merge-b .cm-changedText': { background: 'var(--diff-add)' },
  '&.cm-merge-a .cm-changedText, .cm-deletedChunk .cm-deletedText': { background: 'var(--diff-del)' },
  '.cm-deletedChunk .cm-chunkButtons button': {
    font: 'inherit',
    fontSize: 'var(--fs-xs)',
    padding: '1px 8px',
    marginRight: '4px',
    border: '1px solid var(--line)',
    borderRadius: 'var(--r-sm)',
    background: 'var(--surface)',
    color: 'var(--ink)',
    cursor: 'pointer',
  },
  'html.phone & .cm-deletedLine': {
    whiteSpace: 'pre-wrap',
    overflowWrap: 'anywhere',
  },
  'html.phone & .cm-deletedChunk .cm-chunkButtons button': {
    minWidth: '44px',
    minHeight: '44px',
    fontSize: 'var(--fs-sm)',
  },
  '.cm-deletedChunk .cm-chunkButtons button[name=accept]': {
    background: 'var(--accent)',
    borderColor: 'var(--accent)',
    color: 'white',
  },
});

function touchMergeControl(type: 'accept' | 'reject', action: (event: MouseEvent) => void) {
  const button = document.createElement('button');
  button.type = 'button';
  button.name = type;
  button.textContent = type === 'accept' ? 'Accept' : 'Reject';
  button.onmousedown = (event) => event.preventDefault();
  button.onclick = action;
  return button;
}

export async function createDiff(
  parent: HTMLElement,
  o: Common & { original: string; mode: 'split' | 'inline'; wrap?: boolean },
): Promise<ReviewEditor> {
  const lang = await loadLanguage(o.language);
  const collapse = { margin: 3, minSize: 6 };
  if (o.mode === 'inline') {
    const view = new EditorView({
      parent,
      state: EditorState.create({
        doc: o.current,
        extensions: [
          base(o, lang),
          reviewTheme,
          o.wrap ? EditorView.lineWrapping : [],
          unifiedMergeView({
            original: o.original,
            mergeControls: o.editable && (o.wrap ? touchMergeControl : true),
            collapseUnchanged: collapse,
            syntaxHighlightDeletions: true,
          }),
        ],
      }),
    });
    return { text: () => view.state.doc.toString(), focus: () => view.focus(), destroy: () => view.destroy() };
  }
  const merge = new MergeView({
    parent,
    a: { doc: o.original, extensions: [basicSetup, theme, reviewTheme, lang, readOnly] },
    b: { doc: o.current, extensions: [base(o, lang), reviewTheme] },
    revertControls: o.editable ? 'a-to-b' : undefined,
    collapseUnchanged: collapse,
    gutter: true,
  });
  return {
    text: () => merge.b.state.doc.toString(),
    focus: () => merge.b.focus(),
    destroy: () => merge.destroy(),
  };
}

// ---- Conflicts --------------------------------------------------------------

type Block = {
  /** Document offsets of the whole block, from `<<<<<<<` to the end of `>>>>>>>`'s line. */
  from: number;
  to: number;
  current: string;
  incoming: string;
  currentLabel: string;
  incomingLabel: string;
  /** Line ranges for colouring. */
  currentLines: [number, number];
  incomingLines: [number, number];
};

/** Conflict blocks in a document (`<<<<<<<`, optional `|||||||`, `=======`, `>>>>>>>`). */
export function conflictBlocks(state: EditorState): Block[] {
  const doc = state.doc;
  const blocks: Block[] = [];
  let n = 1;
  while (n <= doc.lines) {
    const start = doc.line(n);
    if (!start.text.startsWith('<<<<<<<')) {
      n++;
      continue;
    }
    let base = -1;
    let mid = -1;
    let end = -1;
    for (let k = n + 1; k <= doc.lines; k++) {
      const t = doc.line(k).text;
      if (t.startsWith('<<<<<<<')) break;
      if (mid < 0 && base < 0 && t.startsWith('|||||||')) base = k;
      else if (mid < 0 && t.startsWith('=======')) mid = k;
      else if (mid > 0 && t.startsWith('>>>>>>>')) {
        end = k;
        break;
      }
    }
    if (mid < 0 || end < 0) {
      n++;
      continue;
    }
    const slice = (a: number, b: number) =>
      a > b ? '' : doc.sliceString(doc.line(a).from, doc.line(b).to) + '\n';
    const curEnd = (base > 0 ? base : mid) - 1;
    const last = doc.line(end);
    blocks.push({
      from: start.from,
      to: Math.min(last.to + 1, doc.length),
      current: slice(n + 1, curEnd),
      incoming: slice(mid + 1, end - 1),
      currentLabel: start.text.slice(7).trim() || 'current',
      incomingLabel: last.text.slice(7).trim() || 'incoming',
      currentLines: [n + 1, curEnd],
      incomingLines: [mid + 1, end - 1],
    });
    n = end + 1;
  }
  return blocks;
}

class ChoiceWidget extends WidgetType {
  constructor(
    readonly block: Block,
    readonly editable: boolean,
  ) {
    super();
  }
  eq(other: ChoiceWidget) {
    return other.block.from === this.block.from && other.block.to === this.block.to;
  }
  toDOM(view: EditorView) {
    const bar = document.createElement('div');
    bar.className = 'cm-conflictBar';
    const choose = (label: string, title: string, text: () => string) => {
      const b = document.createElement('button');
      b.textContent = label;
      b.title = title;
      b.disabled = !this.editable;
      b.onmousedown = (e) => e.preventDefault();
      b.onclick = () => {
        // Found again: earlier edits may have moved the block.
        const now = conflictBlocks(view.state).find((x) => x.from === this.block.from);
        if (!now) return;
        view.dispatch({ changes: { from: now.from, to: now.to, insert: text.call(now) } });
      };
      bar.appendChild(b);
    };
    const blk = this.block;
    choose('Accept current', `Keep ${blk.currentLabel}`, function (this: Block) {
      return this.current;
    });
    choose('Accept incoming', `Keep ${blk.incomingLabel}`, function (this: Block) {
      return this.incoming;
    });
    choose('Accept both', 'Keep both, current first', function (this: Block) {
      return this.current + this.incoming;
    });
    return bar;
  }
  ignoreEvent() {
    return true;
  }
}

const currentLine = Decoration.line({ class: 'cm-conflictCurrent' });
const incomingLine = Decoration.line({ class: 'cm-conflictIncoming' });
const markerLine = Decoration.line({ class: 'cm-conflictMarker' });

function conflictField(editable: boolean) {
  const build = (state: EditorState): DecorationSet => {
    const b = new RangeSetBuilder<Decoration>();
    for (const blk of conflictBlocks(state)) {
      b.add(blk.from, blk.from, Decoration.widget({ widget: new ChoiceWidget(blk, editable), side: -1, block: true }));
      const lines: [number, Decoration][] = [];
      const first = state.doc.lineAt(blk.from).number;
      const last = state.doc.lineAt(Math.max(blk.from, blk.to - 1)).number;
      for (let l = first; l <= last; l++) {
        const inCur = l >= blk.currentLines[0] && l <= blk.currentLines[1];
        const inInc = l >= blk.incomingLines[0] && l <= blk.incomingLines[1];
        lines.push([l, inCur ? currentLine : inInc ? incomingLine : markerLine]);
      }
      for (const [l, d] of lines) {
        const pos = state.doc.line(l).from;
        b.add(pos, pos, d);
      }
    }
    return b.finish();
  };
  return StateField.define<DecorationSet>({
    create: build,
    update: (deco, tr) => (tr.docChanged ? build(tr.state) : deco),
    provide: (f) => EditorView.decorations.from(f),
  });
}

const conflictTheme = EditorView.theme({
  '.cm-conflictCurrent': { backgroundColor: 'var(--diff-add-soft)' },
  '.cm-conflictIncoming': { backgroundColor: 'var(--diff-info-soft)' },
  '.cm-conflictMarker': { color: 'var(--ink-3)', backgroundColor: 'var(--sunken)' },
  '.cm-conflictBar': {
    display: 'flex',
    gap: '6px',
    padding: '4px 8px',
    fontFamily: 'var(--font-ui)',
    backgroundColor: 'var(--chrome)',
    borderTop: '1px solid var(--line)',
  },
  '.cm-conflictBar button': {
    font: 'inherit',
    fontSize: 'var(--fs-xs)',
    padding: '1px 8px',
    border: '1px solid var(--line)',
    borderRadius: 'var(--r-sm)',
    background: 'var(--surface)',
    color: 'var(--ink)',
    cursor: 'pointer',
  },
  '.cm-conflictBar button:hover': { borderColor: 'var(--accent)', color: 'var(--accent)' },
});

export async function createConflictEditor(parent: HTMLElement, o: Common): Promise<ReviewEditor> {
  const lang = await loadLanguage(o.language);
  const view = new EditorView({
    parent,
    state: EditorState.create({
      doc: o.current,
      extensions: [base(o, lang), conflictField(o.editable), conflictTheme],
    }),
  });
  return { text: () => view.state.doc.toString(), focus: () => view.focus(), destroy: () => view.destroy() };
}
