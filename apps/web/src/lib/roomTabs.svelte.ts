// The tabs of a room: its agent (and console) sessions, which come from the
// session tabs in the router, and the files opened from the room's
// explorer. Open files and the explorer panel are remembered in this
// browser; unsaved edits are kept in memory until the page is reloaded, so
// switching tabs never loses them. The room browser's tab is fixed: it is
// there while the browser is on, and only the active tab remembers it.

import { ask } from './confirm.svelte';
import { browser } from './devices.svelte';

/** The browser tab's key; it cannot clash with a path or a `diff:` key. */
export const BROWSER = 'browser';

const FILES_KEY = 'atreon.roomFiles';
const PANEL_KEY = 'atreon.roomExplorer';

type RoomFiles = { files: string[]; active: string | null };

/** Unsaved state of an open file. */
export type Draft = {
  /** Content as last loaded or saved. */
  saved: string;
  /** Content in the editor. */
  text: string;
  version: string | null;
};

function read<T>(key: string, fallback: T): T {
  try {
    const raw = localStorage.getItem(key);
    return raw ? (JSON.parse(raw) as T) : fallback;
  } catch {
    return fallback;
  }
}

function write(key: string, value: unknown) {
  try {
    localStorage.setItem(key, JSON.stringify(value));
  } catch {
    // Kept until reload.
  }
}

export type PanelView = 'files' | 'changes' | 'devices';
type Panel = { open: boolean; width: number; view: PanelView };

/** The saved panel, with a view another version saved replaced. */
function readPanel(): Panel {
  const panel: Panel = { open: true, width: 280, view: 'files', ...read<Partial<Panel>>(PANEL_KEY, {}) };
  if (!['files', 'changes', 'devices'].includes(panel.view)) panel.view = 'files';
  return panel;
}

export const roomTabs = $state({
  rooms: read<Record<string, RoomFiles>>(FILES_KEY, {}),
  /** Unsaved edits by tab key (a file path, or a diff key). */
  drafts: {} as Record<string, Draft>,
  panel: readPanel(),
  /** Bumped after a change is saved, accepted or rejected, so lists refresh. */
  changesTick: 0,
});

/**
 * Tabs that review a Git change are keyed `diff:<scope>:<repo>:<path>`;
 * other tabs are absolute file paths.
 */
export type DiffRef = { scope: 'uncommitted' | 'branch'; repo: string; path: string };

export const diffKey = (d: DiffRef) => `diff:${d.scope}:${d.repo}:${d.path}`;

export function parseDiff(key: string): DiffRef | null {
  const m = /^diff:(uncommitted|branch):([^:]+):(.+)$/.exec(key);
  return m ? { scope: m[1] as DiffRef['scope'], repo: m[2], path: m[3] } : null;
}

export function changed() {
  roomTabs.changesTick++;
}

function entry(room: number): RoomFiles {
  return (roomTabs.rooms[room] ??= { files: [], active: null });
}

function saveFiles() {
  write(FILES_KEY, roomTabs.rooms);
}

export function savePanel() {
  write(PANEL_KEY, roomTabs.panel);
}

export const roomFiles = (room: number | undefined): string[] =>
  room === undefined ? [] : (roomTabs.rooms[room]?.files ?? []);

/** The tab shown instead of the terminal, or null for the session. */
export const activeFile = (room: number | undefined): string | null => {
  const active = room === undefined ? null : (roomTabs.rooms[room]?.active ?? null);
  return active === BROWSER && !browser.enabled ? null : active;
};

export const isDirty = (path: string): boolean => {
  const d = roomTabs.drafts[path];
  return !!d && d.text !== d.saved;
};

/** Opens a file of the room in a tab and shows it. */
export async function openFile(room: number, path: string) {
  const e = entry(room);
  if (!e.files.includes(path)) {
    // A room has one review tab: a new one replaces it, in its place.
    const old = parseDiff(path) ? e.files.find((f) => parseDiff(f)) : undefined;
    if (old) {
      if (isDirty(old)) {
        const name = (parseDiff(old)?.path ?? old).split('/').pop();
        const ok = await ask(`Replace the review of ${name} and discard its unsaved changes?`, {
          confirmLabel: 'Discard',
          danger: true,
        });
        if (!ok) return;
      }
      e.files.splice(e.files.indexOf(old), 1, path);
      delete roomTabs.drafts[old];
    } else {
      e.files.push(path);
    }
  }
  e.active = path;
  saveFiles();
}

/** Shows a file tab that is already open. */
export function showFile(room: number, path: string) {
  entry(room).active = path;
  saveFiles();
}

export function showBrowser(room: number) {
  entry(room).active = BROWSER;
  saveFiles();
}

/** Shows the session instead of a file. */
export function showSession(room: number) {
  const e = roomTabs.rooms[room];
  if (e?.active) {
    e.active = null;
    saveFiles();
  }
}

/** Closes a file tab, asking first when it has unsaved edits. */
export async function closeFile(room: number, path: string) {
  if (isDirty(path)) {
    const name = (parseDiff(path)?.path ?? path).split('/').pop();
    const ok = await ask(`Close ${name} and discard its unsaved changes?`, {
      confirmLabel: 'Discard',
      danger: true,
    });
    if (!ok) return;
  }
  const e = entry(room);
  const i = e.files.indexOf(path);
  if (i < 0) return;
  e.files.splice(i, 1);
  if (e.active === path) e.active = e.files[Math.min(i, e.files.length - 1)] ?? null;
  delete roomTabs.drafts[path];
  saveFiles();
}

export function togglePanel() {
  roomTabs.panel.open = !roomTabs.panel.open;
  savePanel();
}
