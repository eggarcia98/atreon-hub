// Notices when the server was upgraded while this page was open, and loads
// the new UI. Each build has an ID compiled into it and written to
// `/version.json`; a different ID there means the server now serves another
// build. The page then reloads by itself at a quiet moment: when it comes
// back into view, or after a while without input, so typing in a terminal
// or a form is never cut off. When something unsaved would be lost it shows
// a notice with a Reload button instead. Nobody has to clear a cache by hand
// after an upgrade. Terminals reconnect and runs keep going on the server.
import { roomTabs } from './roomTabs.svelte';
import { ui } from './router.svelte';

const BUILD = __ATREON_BUILD__;
const EVERY_MS = 60_000;
const QUIET_MS = 30_000;

let lastInput = Date.now();
let pending = false;

export const update = $state({ available: false });

// Views with their own unsaved edits (the Files editor) register a check.
const unsavedChecks = new Set<() => boolean>();

/** Registers a check for unsaved edits; returns its removal. */
export function trackUnsaved(check: () => boolean): () => void {
  unsavedChecks.add(check);
  return () => unsavedChecks.delete(check);
}

function hasUnsaved(): boolean {
  const drafts = Object.values(roomTabs.drafts).some((d) => d.text !== d.saved);
  // A New room form may hold typing too.
  return drafts || ui.newRoom || [...unsavedChecks].some((check) => check());
}

async function newBuild(): Promise<boolean> {
  try {
    const res = await fetch('/version.json', { cache: 'no-store' });
    // Absent while developing with `pnpm dev`, or on an older server.
    if (!res.ok) return false;
    const { build } = (await res.json()) as { build?: string };
    return !!build && build !== BUILD;
  } catch {
    // Offline or the server is restarting: try again later.
    return false;
  }
}

/** `returning`: the page just came back into view, before any input. */
async function check(returning: boolean): Promise<void> {
  if (update.available) return;
  if (!pending) pending = await newBuild();
  if (!pending) return;
  if (hasUnsaved()) update.available = true;
  else if (returning || Date.now() - lastInput >= QUIET_MS) location.reload();
}

/** Reloads now, after the operator chose to (unsaved edits are lost). */
export function reloadNow(): void {
  location.reload();
}

/** Checks every minute and whenever the page comes back into view. */
export function startUpdateChecks(): () => void {
  const timer = setInterval(() => void check(document.visibilityState === 'hidden'), EVERY_MS);
  const onVisible = () => {
    if (document.visibilityState === 'visible') void check(true);
  };
  const onInput = () => {
    lastInput = Date.now();
  };
  const inputs = ['keydown', 'pointerdown', 'wheel'] as const;
  for (const name of inputs) window.addEventListener(name, onInput, { capture: true, passive: true });
  document.addEventListener('visibilitychange', onVisible);
  window.addEventListener('focus', onVisible);
  void check(true);
  return () => {
    clearInterval(timer);
    for (const name of inputs) window.removeEventListener(name, onInput, { capture: true });
    document.removeEventListener('visibilitychange', onVisible);
    window.removeEventListener('focus', onVisible);
  };
}
