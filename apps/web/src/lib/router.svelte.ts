// Workspace navigation. The hash holds only the main view: the overview
// (#/), a session (#/runs/<id>), #/repositories, #/files, #/agents or
// #/integrations, #/updates or #/settings. Rooms have no address of their own:
// they open in the room window over the current view.
//
// Every move inside the app is a history entry, so the browser's Back (and
// the phone's back gesture) walks back through it: an opened room is an entry
// on the same address that only shows the room window, and going back hides
// it again. Nothing is stopped or closed by going back. Each entry records
// its depth: the number of app entries before it, so the app's own Back
// button knows whether there is anywhere to go back to.

import type { ProposedRoom } from './api';
import type { IconName } from './Icon.svelte';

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

type Place = Exclude<View['kind'], 'session'>;

/** The app's places, in the order the navigation lists them. */
export const PLACES: { kind: Place; label: string; icon: IconName; path: string }[] = [
  { kind: 'home', label: 'Overview', icon: 'home', path: '/' },
  { kind: 'repositories', label: 'Repositories', icon: 'repos', path: '/repositories' },
  { kind: 'files', label: 'Files', icon: 'files', path: '/files' },
  { kind: 'agents', label: 'Agents', icon: 'agents', path: '/agents' },
  { kind: 'integrations', label: 'Integrations', icon: 'plug', path: '/integrations' },
  { kind: 'updates', label: 'Updates', icon: 'download', path: '/updates' },
];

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
  /** A folder the file explorer opens at next. */
  revealPath: null as string | null,
  /** Whether the navigation drawer is open (phone layout only). */
  drawer: false,
  /** Whether a session's simulated device covers the screen (phone layout only). */
  devices: false,
});

/** What the app keeps in each history entry. */
type Entry = { depth: number; room?: number; devices?: boolean };

function entry(): Entry {
  const state = history.state as Partial<Entry> | null;
  return {
    depth: typeof state?.depth === 'number' ? state.depth : 0,
    room: typeof state?.room === 'number' ? state.room : undefined,
    devices: state?.devices === true || undefined,
  };
}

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
    ui.view = { kind: 'home' };
    // Older links to a room page open its window over the overview.
    if (parts[0] === 'rooms' && parts[1] && Number(parts[1]) > 0) {
      history.replaceState({ ...entry(), room: Number(parts[1]) }, '', '#/');
    }
  }
}

/** Shows what the current history entry holds. */
function sync() {
  ui.drawer = false;
  parse(location.hash);
  ui.inspect = entry().room ?? null;
  ui.devices = entry().devices ?? false;
}

sync();
// Back, forward, and addresses typed or linked by hand.
window.addEventListener('popstate', sync);
window.addEventListener('hashchange', sync);

const sameAddress = (path: string) => (location.hash || '#/') === `#${path}`;

export function go(path: string): void {
  if (sameAddress(path) && entry().room === undefined && !entry().devices) {
    ui.drawer = false;
    return;
  }
  history.pushState({ depth: entry().depth + 1 } satisfies Entry, '', `#${path}`);
  sync();
}

export function openSession(run: string): void {
  go(`/runs/${run}`);
}

/** Opens the file explorer at a folder, such as a room worktree. */
export function openFiles(path: string): void {
  ui.revealPath = path;
  go('/files');
}

/** Opens the new-room window, empty, as a pre-room, or filled from a proposal. */
export function newRoom(options: { pre?: boolean; prefill?: RoomPrefill } = {}): void {
  ui.newPreRoom = options.pre ?? false;
  ui.roomPrefill = options.prefill ?? null;
  ui.drawer = false;
  closeRoom();
  ui.newRoom = true;
}

export function closeNewRoom(): void {
  ui.newRoom = false;
  ui.newPreRoom = false;
  ui.roomPrefill = null;
}

/** Shows the room window; Back hides it again. */
export function openRoom(id: number): void {
  closeNewRoom();
  ui.drawer = false;
  // The room window shows instead of a device; Back returns to the device.
  ui.devices = false;
  const current = entry();
  if (current.room === undefined) {
    history.pushState({ depth: current.depth + 1, room: id } satisfies Entry, '', location.hash || '#/');
  } else {
    history.replaceState({ ...current, room: id } satisfies Entry, '', location.hash || '#/');
  }
  ui.inspect = id;
}

/** Hides the room window, as Back would. */
export function closeRoom(): void {
  const current = entry();
  if (current.room === undefined) {
    ui.inspect = null;
  } else if (current.depth > 0) {
    // The entry before is the same view without the room.
    history.back();
  } else {
    history.replaceState({ depth: 0 } satisfies Entry, '', location.hash || '#/');
    ui.inspect = null;
  }
}

/** Shows the session's simulated device over the whole screen; Back leaves it. */
export function openDevices(): void {
  ui.drawer = false;
  history.pushState({ depth: entry().depth + 1, devices: true } satisfies Entry, '', location.hash || '#/');
  ui.devices = true;
}

/** Leaves the device, as Back would. */
export function closeDevices(): void {
  const current = entry();
  ui.devices = false;
  if (!current.devices) return;
  if (current.depth > 0) history.back();
  else history.replaceState({ depth: 0 } satisfies Entry, '', location.hash || '#/');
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
