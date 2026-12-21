<script lang="ts" module>
  import type { Room } from './api';
  import { isOpen, roomOfRun } from './data.svelte';
  import { ui } from './router.svelte';
  import { roomFiles } from './roomTabs.svelte';
  import { stateLabel } from './StateBadge.svelte';

  export type RoomStatus = 'active' | 'suspended' | 'stopped' | 'error';

  /** Whether this browser has a tab of the room open: a session, the console or a file. */
  function inUse(room: number): boolean {
    return roomFiles(room).length > 0 || ui.tabs.some((run) => roomOfRun(run) === room);
  }

  /**
   * What a room's indicator shows: its setup or closing first, then its
   * session. Active means running with a tab of the room open here; a
   * session left running with its tabs closed, or ended without Stop, is
   * suspended.
   */
  export function roomStatus(t: Room): { status: RoomStatus; label: string } {
    if (t.state === 'provision_failed') return { status: 'error', label: stateLabel(t.state) };
    if (!isOpen(t)) return { status: 'stopped', label: `Room ${t.state}` };
    if (t.active_run || t.active_console) {
      return inUse(t.id)
        ? { status: 'active', label: t.active_run ? 'Active session' : 'Active console' }
        : { status: 'suspended', label: 'Session suspended: still running, with its tabs closed' };
    }
    if (t.state !== 'ready') return { status: 'stopped', label: stateLabel(t.state) };
    if (!t.last_run_state) return { status: 'stopped', label: 'No session yet' };
    if (t.last_run_state === 'stopped') return { status: 'stopped', label: 'Session stopped' };
    return {
      status: 'suspended',
      label:
        t.last_run_state === 'interrupted'
          ? 'Session suspended: the server cut it off'
          : 'Session suspended: the agent exited',
    };
  }
</script>

<script lang="ts">
  // A room's session as a status light: a solid dot in a soft ring of its
  // own colour. Round, so it is not taken for the app's square mark.
  let { room }: { room: Room } = $props();

  const shown = $derived(roomStatus(room));
</script>

<span class="light {shown.status}" role="img" aria-label={shown.label} title={shown.label}></span>

<style>
  /* 12px in all: a 7px dot and a 2.5px ring. */
  .light {
    --c: var(--ink-3);
    flex-shrink: 0;
    width: 7px;
    height: 7px;
    margin: 2.5px;
    border-radius: 50%;
    background: var(--c);
    box-shadow: 0 0 0 2.5px color-mix(in oklch, var(--c) 20%, transparent);
  }

  .active {
    --c: var(--accent);
  }

  .suspended {
    --c: var(--suspended);
  }

  .error {
    --c: var(--danger);
  }
</style>
