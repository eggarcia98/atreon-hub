<script lang="ts">
  import {
    api,
    errorMessage,
    FINDING_STATUSES,
    FINDING_TYPES,
    SEVERITIES,
    type Findings,
    type FindingStatus,
    type FindingType,
    type Severity,
    type Room,
  } from './api';

  let {
    room,
    findings,
    onchange,
  }: { room: Room; findings: Findings; onchange: () => Promise<void> } = $props();

  let error = $state('');
  let busy = $state(false);
  let adding = $state(false);
  let open = $state<string | null>(null);

  let repository = $state('');
  let type = $state<FindingType>('bug');
  let severity = $state<Severity>('medium');
  let title = $state('');
  let description = $state('');
  let location = $state('');
  let action = $state('');

  function startAdding() {
    repository = repository || room.members[0]?.repo_id || '';
    adding = true;
  }

  async function run(fn: () => Promise<unknown>): Promise<boolean> {
    busy = true;
    error = '';
    try {
      await fn();
      return true;
    } catch (e) {
      error = errorMessage(e);
      return false;
    } finally {
      busy = false;
      await onchange();
    }
  }

  async function add() {
    const done = await run(() =>
      api.createFinding(room.id, {
        repository,
        type,
        severity,
        title,
        description,
        location: location.trim() || null,
        action: action.trim() || null,
      }),
    );
    if (done) {
      adding = false;
      title = description = location = action = '';
    }
  }

  function setStatus(id: string, status: FindingStatus) {
    void run(() => api.setFindingStatus(room.id, id, status));
  }
</script>

<div class="card">
  <div class="head">
    <h2>Findings</h2>
    {#if !adding}<button onclick={startAdding}>Add finding</button>{/if}
  </div>
  {#if error}<p class="error">{error}</p>{/if}

  {#if adding}
    <div class="form">
      <div class="row">
        <label>
          Repository
          <select bind:value={repository}>
            {#each room.members as m (m.repo_id)}<option value={m.repo_id}>{m.repo_id}</option>{/each}
          </select>
        </label>
        <label>
          Type
          <select bind:value={type}>
            {#each FINDING_TYPES as t (t)}<option value={t}>{t}</option>{/each}
          </select>
        </label>
        <label>
          Severity
          <select bind:value={severity}>
            {#each SEVERITIES as s (s)}<option value={s}>{s}</option>{/each}
          </select>
        </label>
        <label class="grow">
          Title
          <input bind:value={title} maxlength="200" placeholder="One line" />
        </label>
      </div>
      <label>
        Description
        <textarea bind:value={description} rows="4"></textarea>
      </label>
      <div class="row">
        <label class="grow">
          Location (optional, repository-relative)
          <input bind:value={location} placeholder="src/auth.rs:42" />
        </label>
      </div>
      <label>
        Suggested action (optional)
        <textarea bind:value={action} rows="2"></textarea>
      </label>
      <div class="row">
        <button class="primary" disabled={busy || !title.trim() || !description.trim()} onclick={add}>
          Save finding
        </button>
        <button disabled={busy} onclick={() => (adding = false)}>Cancel</button>
      </div>
    </div>
  {/if}

  {#if findings.findings.length === 0 && findings.invalid.length === 0}
    <p class="muted">
      No findings yet. Add one here, or ask the agent to "add a finding"; it uses
      <code>atreon finding add</code>.
    </p>
  {:else}
    <!-- svelte-ignore a11y_no_noninteractive_tabindex (keyboard scrolling) -->
    <div class="table-scroll" role="region" aria-label="Findings table" tabindex="0">
      <table class="stack">
        <thead>
          <tr><th>Severity</th><th>Type</th><th>Repository</th><th>Title</th><th>Origin</th><th>Status</th></tr>
        </thead>
        <tbody>
          {#each findings.findings as f (f.id)}
            <tr>
              <td><span class="badge {f.severity}">{f.severity}</span></td>
              <td>{f.type}</td>
              <td>{f.repository}</td>
              <td class="full">
                <button class="link" onclick={() => (open = open === f.id ? null : f.id)}>
                  {f.title}
                </button>
                {#if open === f.id}
                  <div class="detail">
                    <p class="pre">{f.description}</p>
                    {#if f.location}<p><span class="muted">Location:</span> <code>{f.location}</code></p>{/if}
                    {#if f.action}<p class="muted">Suggested action:</p><p class="pre">{f.action}</p>{/if}
                    <p class="muted mono">
                      {f.id} · {new Date(f.created_at).toLocaleString()}
                    </p>
                  </div>
                {/if}
              </td>
              <td>{f.origin}</td>
              <td>
                <select
                  value={f.status}
                  disabled={busy}
                  onchange={(e) => setStatus(f.id, e.currentTarget.value as FindingStatus)}
                >
                  {#each FINDING_STATUSES as s (s)}<option value={s}>{s}</option>{/each}
                </select>
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
    {#if findings.invalid.length > 0}
      <h3 class="error">Invalid files</h3>
      <p class="muted">
        These files in <code>.atreon/findings/</code> failed validation (for example after a hand
        edit). They are kept as they are; fix or remove them by hand.
      </p>
      <ul>
        {#each findings.invalid as f (f.file)}
          <li><code>{f.file}</code>: <span class="error">{f.error}</span></li>
        {/each}
      </ul>
    {/if}
  {/if}
</div>

<style>
  .head {
    display: flex;
    justify-content: space-between;
    align-items: baseline;
  }

  .form {
    display: flex;
    flex-direction: column;
    gap: 10px;
    margin-bottom: 16px;
    padding-bottom: 16px;
    border-bottom: 1px solid var(--line);
  }

  .grow {
    flex: 1;
    min-width: 200px;
  }

  .grow input {
    width: 100%;
  }

  button.link {
    border: none;
    background: none;
    padding: 0;
    color: var(--accent);
    text-align: left;
  }

  .detail {
    margin-top: 8px;
  }

  .detail p {
    margin: 4px 0;
  }

  .pre {
    white-space: pre-wrap;
  }

  h3 {
    margin-top: 16px;
    font-size: var(--fs-base);
  }
</style>
