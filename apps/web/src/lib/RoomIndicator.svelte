<script lang="ts" module>
  import type { Room } from './api';
  import { stateLabel } from './StateBadge.svelte';

  export type RoomStatus = 'stopped' | 'error' | 'other';

  /**
   * Grey for a stopped session, a room with no session yet and a closed
   * room; red for a failed setup; blue for every other state. The label
   * says which one.
   */
  export function roomStatus(t: Room): { status: RoomStatus; label: string } {
    if (t.state === 'provision_failed') return { status: 'error', label: stateLabel(t.state) };
    if (t.state === 'closed' || t.state === 'released') return { status: 'stopped', label: `Room ${t.state}` };
    if (t.active_run) return { status: 'other', label: 'Session running' };
    if (t.active_console) return { status: 'other', label: 'Console running' };
    if (t.state !== 'ready') return { status: 'other', label: stateLabel(t.state) };
    if (!t.last_run_state) return { status: 'stopped', label: 'No session yet' };
    if (t.last_run_state === 'stopped') return { status: 'stopped', label: 'Session stopped' };
    if (t.last_run_state === 'interrupted') return { status: 'other', label: 'Session cut off by a server restart' };
    return { status: 'other', label: 'Session ended without Stop' };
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

  .other {
    --c: var(--session);
  }

  .error {
    --c: var(--danger);
  }
</style>
