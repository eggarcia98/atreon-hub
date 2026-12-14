<script lang="ts">
  // Floats at the top when a pre-room's agent writes or changes its
  // proposal. Dismissing hides that version in this browser; a newer one
  // shows again.
  import { data } from './data.svelte';
  import Icon from './Icon.svelte';
  import ProposalView from './ProposalView.svelte';
  import { openRoom, ui } from './router.svelte';

  const SEEN_KEY = 'atreon.proposalsSeen';

  function readSeen(): Record<string, string> {
    try {
      const saved = JSON.parse(localStorage.getItem(SEEN_KEY) ?? '{}');
      return saved && typeof saved === 'object' ? saved : {};
    } catch {
      return {};
    }
  }

  let seen = $state<Record<string, string>>(readSeen());

  function markSeen(room: number, version: string) {
    // Forget pre-rooms that are gone.
    const live = new Set(data.rooms.map((t) => String(t.id)));
    seen = Object.fromEntries(Object.entries(seen).filter(([id]) => live.has(id)));
    seen[String(room)] = version;
    try {
      localStorage.setItem(SEEN_KEY, JSON.stringify(seen));
    } catch {
      // Lasts until reload.
    }
  }

  // The newest proposal not yet dismissed; nothing while a window is open.
  const shown = $derived.by(() => {
    if (ui.newRoom || ui.inspect !== null) return null;
    const pending = data.rooms.filter(
      (t) =>
        t.pre_room &&
        t.proposal &&
        (t.proposal.verdict || t.proposal.rooms.length) &&
        seen[String(t.id)] !== t.proposal.updated_at,
    );
    pending.sort((a, b) => b.proposal!.updated_at.localeCompare(a.proposal!.updated_at));
    return pending[0] ?? null;
  });
</script>

{#if shown}
  {@const proposal = shown.proposal!}
  <div class="popup" role="status" aria-live="polite">
    <div class="head">
      <Icon name="file-text" size={15} />
      <span class="grow">Pre-room <strong>{shown.title}</strong> #{shown.id} has a proposal</span>
      <button class="small" onclick={() => openRoom(shown.id)}>Details</button>
      <button
        class="icon"
        aria-label="Dismiss"
        title="Hide until the agent changes it"
        onclick={() => markSeen(shown.id, proposal.updated_at)}><Icon name="x" size={14} /></button
      >
    </div>
    <ProposalView {proposal} compact oncreate={() => markSeen(shown.id, proposal.updated_at)} />
  </div>
{/if}

<style>
  .popup {
    position: fixed;
    top: 12px;
    left: 50%;
    z-index: 40;
    display: flex;
    flex-direction: column;
    gap: 10px;
    width: min(560px, calc(100vw - 32px));
    max-height: calc(100vh - 48px);
    overflow: auto;
    padding: 12px 14px;
    border: 1px solid var(--line);
    border-radius: var(--r-md);
    background: var(--surface);
    box-shadow: var(--shadow-raise);
    color: var(--ink);
    transform: translateX(-50%);
  }

  /* Phone: under the notch, edge to edge with a small margin. */
  :global(html.phone) .popup {
    top: calc(8px + env(safe-area-inset-top));
    width: calc(100vw - 16px - env(safe-area-inset-left) - env(safe-area-inset-right));
    max-height: calc(100dvh - 24px - env(safe-area-inset-top) - env(safe-area-inset-bottom));
  }

  .head {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .grow {
    flex: 1;
    min-width: 0;
  }
</style>
