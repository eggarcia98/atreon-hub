// Data shared by the sidebar, the overview and the session tabs: the room
// list, refreshed every few seconds while the window is visible, and the
// runs behind open tabs.
import { SvelteSet } from 'svelte/reactivity';
import { api, errorMessage, isConnectionError, type Activity, type PullRequests, type Run, type Room } from './api';

export const reconnectingTerminals = new SvelteSet<symbol>();

export const data = $state({
  rooms: [] as Room[],
  loaded: false,
  reconnecting: false,
  error: '',
  /** Runs behind session tabs, by ID. */
  runs: {} as Record<string, Run>,
  /** What each live run appears to be doing, by run ID. */
  activity: {} as Record<string, Activity>,
  /** Pull requests of room branches; `null` until first read. */
  pulls: null as PullRequests | null,
});

async function refreshActivity(): Promise<void> {
  try {
    data.activity = await api.activity();
  } catch {
    // Rows show no activity until the next poll.
  }
}

/** Pull requests change slowly and cost a `gh` call each: read every minute. */
export async function refreshPulls(): Promise<void> {
  try {
    data.pulls = await api.pullRequests();
  } catch {
    // Keep the last answer.
  }
}

let roomsRequest = 0;

export async function refreshRooms(): Promise<void> {
  const request = ++roomsRequest;
  try {
    const rooms = await api.rooms();
    if (request !== roomsRequest) return;
    data.rooms = rooms;
    data.reconnecting = false;
    data.error = '';
    data.loaded = true;
  } catch (e) {
    if (request !== roomsRequest) return;
    data.reconnecting = isConnectionError(e);
    data.error = data.reconnecting ? '' : errorMessage(e);
  }
}

/** Loads a run, unless it is known and has ended. */
export async function refreshRun(id: string, force = false): Promise<Run | undefined> {
  const known = data.runs[id];
  if (known && known.ended_at && !force) return known;
  try {
    const run = await api.run(id);
    data.runs[id] = run;
    return run;
  } catch {
    return known;
  }
}

const pending = new Set<string>();

/** Loads a run once, to learn its tool; its state may be stale. */
export function ensureRun(id: string | null | undefined): Run | undefined {
  if (!id) return undefined;
  if (!data.runs[id] && !pending.has(id)) {
    pending.add(id);
    void refreshRun(id).finally(() => pending.delete(id));
  }
  return data.runs[id];
}

export function startPolling(tabs: () => string[]): () => void {
  let pollingRooms = false;
  const tick = () => {
    if (document.visibilityState !== 'visible') return;
    if (!pollingRooms) {
      pollingRooms = true;
      void refreshRooms().finally(() => (pollingRooms = false));
    }
    void refreshActivity();
    for (const id of tabs()) void refreshRun(id);
    if (++ticks % 12 === 1) void refreshPulls();
  };
  let ticks = 0;
  tick();
  const timer = setInterval(tick, 5000);
  document.addEventListener('visibilitychange', tick);
  window.addEventListener('online', tick);
  return () => {
    clearInterval(timer);
    document.removeEventListener('visibilitychange', tick);
    window.removeEventListener('online', tick);
  };
}

export const isOpen = (t: Room) => t.state !== 'closed' && t.state !== 'released';

export function roomById(id: number | undefined): Room | undefined {
  return id === undefined ? undefined : data.rooms.find((t) => t.id === id);
}

/** The ID of the room a run (agent or console) belongs to, once known. */
export function roomOfRun(run: string): number | undefined {
  return data.runs[run]?.room_id ?? data.rooms.find((t) => t.active_run === run || t.active_console === run)?.id;
}

/** "3 min ago", "2 h ago", "Mar 4". */
export function ago(iso: string | null | undefined): string {
  if (!iso) return '';
  const then = new Date(iso).getTime();
  const s = Math.max(0, (Date.now() - then) / 1000);
  if (s < 60) return 'just now';
  if (s < 3600) return `${Math.floor(s / 60)} min ago`;
  if (s < 86400) return `${Math.floor(s / 3600)} h ago`;
  if (s < 7 * 86400) return `${Math.floor(s / 86400)} d ago`;
  return new Date(iso).toLocaleDateString(undefined, { month: 'short', day: 'numeric' });
}
