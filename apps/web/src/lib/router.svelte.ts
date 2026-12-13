// Workspace navigation. The hash holds only the main view: the overview
// (#/), a session (#/runs/<id>), #/repositories, #/files, #/agents or
// #/integrations, #/updates or #/settings. Rooms have no address of their own: they open in the room
// window over the current view.

import type { ProposedRoom } from './api';

/** A proposed room, and the pre-room that proposed it. */
export type RoomPrefill = ProposedRoom & { from: number };

export type View =
  | { kind: 'home' }
  | { kind: 'repositories' }
  | { kind: 'agents' }
  | { kind: 'files' }
  | { kind: 'integrations' }
  | { kind: 'updates' }
  | { kind: 'settings' }
  | { kind: 'session'; run: string };

const TABS_KEY = 'atreon.tabs';

function readTabs(): string[] {
  try {
    const saved = JSON.parse(localStorage.getItem(TABS_KEY) ?? '[]');
    return Array.isArray(saved) ? saved.filter((t) => typeof t === 'string') : [];
  } catch {
    return [];
  }
}

function saveTabs() {
  try {
    localStorage.setItem(TABS_KEY, JSON.stringify(ui.tabs));
  } catch {
    // Tabs last until reload.
  }
}

export const ui = $state({
  view: { kind: 'home' } as View,
  /** Session tabs, as run IDs, in this browser. */
  tabs: readTabs(),
  /** The room shown in the room window, if any. */
  inspect: null as number | null,
  /** Whether the new-room window is open. */
  newRoom: false,
  /** Whether it creates a pre-room instead. */
  newPreRoom: false,
  /** Values a pre-room's proposal fills the new-room window with. */
  roomPrefill: null as RoomPrefill | null,
  /** A file-explorer root to reveal when the Files view opens. */
  /** A folder the file explorer opens at next. */
  revealPath: null as string | null,
});

function parse(hash: string) {
  const parts = hash.replace(/^#/, '').split('/').filter(Boolean);
  if (parts[0] === 'runs' && parts[1]) {
    const run = parts[1];
    if (!ui.tabs.includes(run)) {
      ui.tabs.push(run);
      saveTabs();
    }
    ui.view = { kind: 'session', run };
  } else if (parts[0] === 'repositories') {
    ui.view = { kind: 'repositories' };
  } else if (parts[0] === 'agents') {
    ui.view = { kind: 'agents' };
  } else if (parts[0] === 'files') {
    ui.view = { kind: 'files' };
  } else if (parts[0] === 'integrations') {
    ui.view = { kind: 'integrations' };
  } else if (parts[0] === 'updates') {
    ui.view = { kind: 'updates' };
  } else if (parts[0] === 'settings') {
    ui.view = { kind: 'settings' };
  } else {
    // Older links to a room page open its window over the overview.
    if (parts[0] === 'rooms' && parts[1] && Number(parts[1]) > 0) ui.inspect = Number(parts[1]);
    ui.view = { kind: 'home' };
  }
}

parse(location.hash);
window.addEventListener('hashchange', () => parse(location.hash));

export function go(path: string): void {
  if (path.startsWith('/runs/')) ui.inspect = null;
  location.hash = path;
}

export function openSession(run: string): void {
  go(`/runs/${run}`);
}

/** Opens the file explorer at a folder, such as a room worktree. */
export function openFiles(path: string): void {
  ui.inspect = null;
  ui.revealPath = path;
  go('/files');
}

/** Opens the new-room window, empty, as a pre-room, or filled from a proposal. */
export function newRoom(options: { pre?: boolean; prefill?: RoomPrefill } = {}): void {
  ui.newPreRoom = options.pre ?? false;
  ui.roomPrefill = options.prefill ?? null;
  ui.inspect = null;
  ui.newRoom = true;
}

export function closeNewRoom(): void {
  ui.newRoom = false;
  ui.newPreRoom = false;
  ui.roomPrefill = null;
}

export function openRoom(id: number): void {
  closeNewRoom();
  ui.inspect = id;
}

/** Removes session tabs that are not shown (runs keep going). */
export function dropTabs(runs: string[]): void {
  const before = ui.tabs.length;
  ui.tabs = ui.tabs.filter((t) => !runs.includes(t) || (ui.view.kind === 'session' && ui.view.run === t));
  if (ui.tabs.length !== before) saveTabs();
}

/**
 * Closes a session tab; the run itself keeps going. When it was shown,
 * `next` (another session of the same room) is shown instead, or the
 * overview.
 */
export function closeTab(run: string, next?: string): void {
  const i = ui.tabs.indexOf(run);
  if (i < 0) return;
  ui.tabs.splice(i, 1);
  saveTabs();
  if (ui.view.kind === 'session' && ui.view.run === run) {
    go(next ? `/runs/${next}` : '/');
  }
}
