<script lang="ts">
  // Confirms deleting a global skill: every copy in the service user's
  // home is removed, with any files beside its SKILL.md.
  import { onMount } from 'svelte';
  import { AGENT_LABELS, api, errorMessage, type SkillDetail } from './api';

  let { name, ondeleted, oncancel }: { name: string; ondeleted: () => void; oncancel: () => void } =
    $props();

  let detail = $state<SkillDetail | null>(null);
  let error = $state('');
  let busy = $state(false);

  const editable = $derived(detail?.copies.filter((c) => !c.read_only) ?? []);
  const kept = $derived(detail?.copies.filter((c) => c.read_only) ?? []);

  onMount(async () => {
    try {
      detail = await api.skill(name);
    } catch (e) {
      error = errorMessage(e);
    }
  });

  async function remove() {
    if (!detail) return;
    busy = true;
    error = '';
    try {
      await api.deleteSkill(name, detail.version);
      ondeleted();
    } catch (e) {
      error = errorMessage(e);
    } finally {
      busy = false;
    }
  }
</script>

<svelte:window onkeydown={(e) => e.key === 'Escape' && !busy && oncancel()} />

<div class="backdrop" role="presentation" onclick={oncancel}></div>
<div class="modal card" role="alertdialog" aria-modal="true" aria-labelledby="delete-title">
  <h2 id="delete-title">Delete {name}?</h2>
  {#if error}<p class="error">{error}</p>{/if}
  {#if !detail && !error}<p class="muted">Loading…</p>{/if}
  {#if detail}
    {#if editable.length > 0}
      <p>
        These folders are deleted, with every file in them. This cannot be undone.
      </p>
      <ul>
        {#each editable as c (c.location)}
          <li>
            <span class="mono">{c.location}</span>
            <span class="muted small">
              — {c.tools.map((t) => AGENT_LABELS[t] ?? t).join(', ')}
              {#if c.has_other_files}· has other files{/if}
            </span>
          </li>
        {/each}
      </ul>
    {/if}
    {#if kept.length > 0}
      <p class="muted small">
        Kept, because the hub does not change copies outside the service user's home:
        {#each kept as c, i (c.location)}{i > 0 ? ', ' : ''}<span class="mono">{c.location}</span
          >{/each}.
      </p>
    {/if}
  {/if}
  <div class="row">
    <button class="danger" disabled={busy || !detail || editable.length === 0} onclick={remove}>
      {busy ? 'Deleting…' : 'Delete skill'}
    </button>
    <button disabled={busy} onclick={oncancel}>Cancel</button>
  </div>
</div>

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    background: rgb(0 0 0 / 45%);
    z-index: 10;
  }

  .modal {
    position: fixed;
    top: 50%;
    left: 50%;
    transform: translate(-50%, -50%);
    width: min(520px, calc(100vw - 32px));
    max-height: calc(100vh - 64px);
    overflow: auto;
    z-index: 11;
    margin: 0;
  }

  ul {
    margin: 0 0 12px;
    padding-left: 18px;
  }

  li {
    margin: 4px 0;
    overflow-wrap: anywhere;
  }

  .small {
    font-size: 12.5px;
  }
</style>
