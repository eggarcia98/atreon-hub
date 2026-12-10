<script lang="ts">
  // A pre-room agent's proposal: its verdict, its feedback and the rooms it
  // suggests, each with a button that opens the new-room window filled in.
  // Everything here is agent text: shown as text, never as HTML.
  import { defaultBranch, type Proposal, type ProposedRoom, type Verdict } from './api';
  import Icon from './Icon.svelte';
  import { newRoom } from './router.svelte';

  let {
    proposal,
    compact = false,
    oncreate,
  }: { proposal: Proposal; compact?: boolean; oncreate?: () => void } = $props();

  const VERDICT: Record<Verdict, string> = {
    worth: 'Worth a room',
    not_worth: 'Not worth a room',
    unsure: 'Unsure',
  };

  function create(r: ProposedRoom) {
    oncreate?.();
    newRoom({ prefill: { ...r, findings: [...r.findings], repositories: r.repositories.map((p) => ({ ...p })), from: proposal.room } });
  }
</script>

<div class="proposal" class:compact>
  {#if proposal.verdict}
    <span class="verdict {proposal.verdict}">{VERDICT[proposal.verdict]}</span>
  {/if}
  {#if proposal.summary}<p class="summary">{proposal.summary}</p>{/if}
  {#if proposal.rooms.length}
    <ul>
      {#each proposal.rooms as r (r.title)}
        <li>
          <div class="grow">
            <strong>{r.title}</strong>
            <span class="muted small">
              {r.kind} ·
              <span class="mono">{r.branch || defaultBranch(r.kind, r.title, null)}</span>
              · {r.repositories.map((p) => p.repo_id + (p.base_ref ? ` from ${p.base_ref}` : '')).join(', ')}
              {#if r.findings.length}· {r.findings.length} {r.findings.length === 1 ? 'finding' : 'findings'}{/if}
            </span>
            {#if r.notes && !compact}<p class="notes">{r.notes}</p>{/if}
          </div>
          <button class="small primary" onclick={() => create(r)} title="Open the new-room window filled with this room">
            <Icon name="plus" size={13} />Create room
          </button>
        </li>
      {/each}
    </ul>
  {:else if !compact}
    <p class="muted">No room proposed.</p>
  {/if}
</div>

<style>
  .proposal {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 8px;
  }

  .verdict {
    padding: 1px 8px;
    border-radius: var(--r-sm);
    background: var(--chrome);
    font-size: var(--fs-sm);
    font-weight: 600;
  }

  .verdict.worth {
    color: var(--ok);
  }

  .verdict.not_worth {
    color: var(--danger);
  }

  .summary,
  .notes {
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }

  .compact .summary {
    display: -webkit-box;
    -webkit-line-clamp: 4;
    line-clamp: 4;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }

  .notes {
    margin-top: 4px;
    color: var(--ink-2);
  }

  ul {
    align-self: stretch;
    display: flex;
    flex-direction: column;
    gap: 6px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  li {
    display: flex;
    align-items: flex-start;
    gap: 10px;
    padding: 8px 10px;
    border: 1px solid var(--line);
    border-radius: var(--r-md);
  }

  .grow {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .small {
    font-size: var(--fs-sm);
  }
</style>
