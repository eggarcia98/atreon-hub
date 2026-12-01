<script lang="ts">
  import {
    api,
    ApiError,
    errorMessage,
    newIdempotencyKey,
    type Findings,
    type HandoffEdit,
    type HandoffPreview,
    type HandoffState,
    type LaunchOptions,
    type Session,
    type Task,
    type Tool,
  } from './api';
  import { go } from './router.svelte';

  let {
    task,
    current,
    findings,
    sessions,
    tool,
    options,
    canLaunch,
    onchange,
  }: {
    task: Task;
    current: HandoffState;
    findings: Findings;
    sessions: Session[];
    tool: Tool | undefined;
    options: LaunchOptions;
    canLaunch: boolean;
    onchange: () => Promise<void>;
  } = $props();

  type Draft = {
    goal: string;
    progress: string;
    decisions: string;
    nextSteps: string;
    findingIds: string[];
    sourceSession: string;
  };

  function toDraft(s: HandoffState): Draft {
    const h = s.handoff;
    return {
      goal: h?.goal ?? '',
      progress: h?.progress ?? '',
      decisions: (h?.decisions ?? []).join('\n'),
      nextSteps: (h?.next_steps ?? []).join('\n'),
      findingIds: [...(h?.finding_ids ?? [])],
      sourceSession: h?.source_session_id ?? '',
    };
  }

  const lines = (text: string) =>
    text
      .split('\n')
      .map((l) => l.trim())
      .filter((l) => l !== '');

  function toEdit(d: Draft): HandoffEdit {
    return {
      goal: d.goal,
      progress: d.progress,
      decisions: lines(d.decisions),
      next_steps: lines(d.nextSteps),
      finding_ids: d.findingIds,
      source_session_id: d.sourceSession || null,
      source_run_id: null,
    };
  }

  // The saved state the draft started from; reset when the server's
  // handoff changes (after a save or reload).
  let draft = $state<Draft>(toDraft({ handoff: null, error: null }));
  let saved = $state('');
  $effect(() => {
    const fresh = JSON.stringify(toDraft(current));
    if (fresh !== saved) {
      saved = fresh;
      draft = toDraft(current);
    }
  });
  const dirty = $derived(JSON.stringify(draft) !== saved);

  let error = $state('');
  let busy = $state(false);
  let preview = $state<HandoffPreview | null>(null);
  // Describe every task worktree (path, branch) and say they work together.
  let describeRepositories = $state(true);

  async function save() {
    busy = true;
    error = '';
    try {
      await api.saveHandoff(task.id, toEdit(draft));
      preview = null;
    } catch (e) {
      error = errorMessage(e);
    } finally {
      busy = false;
      await onchange();
    }
  }

  function toggleFinding(id: string, on: boolean) {
    draft.findingIds = on ? [...draft.findingIds, id] : draft.findingIds.filter((x) => x !== id);
  }

  async function showPreview() {
    busy = true;
    error = '';
    try {
      preview = await api.previewHandoff(task.id, {
        tool: options.tool,
        anchor: options.anchor,
        scope: options.scope,
        describe_repositories: task.members.length > 1 && describeRepositories,
      });
    } catch (e) {
      error = errorMessage(e);
    } finally {
      busy = false;
    }
  }

  async function confirmAndStart() {
    if (!preview) return;
    busy = true;
    error = '';
    try {
      const run = await api.launch(
        task.id,
        { ...options, tool: preview.tool, anchor: preview.anchor, scope: preview.scope },
        newIdempotencyKey(),
        { text: preview.text, describeRepositories: preview.describe_repositories },
      );
      go(`/runs/${run.id}`);
    } catch (e) {
      error = errorMessage(e);
      if (e instanceof ApiError && e.code === 'handoff_changed') preview = null;
      busy = false;
      await onchange();
    }
  }

  // Selected findings that are no longer valid stay listed so they can be
  // removed.
  const missing = $derived(
    draft.findingIds.filter((id) => !findings.findings.some((f) => f.id === id)),
  );
</script>

<div class="card">
  <h2>Handoff</h2>
  <p class="muted">
    Context for a <em>new</em> session (any tool). Only you edit it; it is sent to an agent only when
    you start a session from it and confirm the exact text.
  </p>
  {#if current.error}
    <p class="error">
      {current.error}. Saving replaces the file with what is shown below.
    </p>
  {/if}
  {#if error}<p class="error">{error}</p>{/if}

  <div class="form">
    <label>
      Goal
      <textarea bind:value={draft.goal} rows="2"></textarea>
    </label>
    <label>
      Progress so far
      <textarea bind:value={draft.progress} rows="3"></textarea>
    </label>
    <div class="cols">
      <label>
        Decisions (one per line)
        <textarea bind:value={draft.decisions} rows="3"></textarea>
      </label>
      <label>
        Next steps (one per line)
        <textarea bind:value={draft.nextSteps} rows="3"></textarea>
      </label>
    </div>
    {#if findings.findings.length > 0 || missing.length > 0}
      <fieldset>
        <legend>Related findings</legend>
        {#each findings.findings as f (f.id)}
          <label class="check">
            <input
              type="checkbox"
              checked={draft.findingIds.includes(f.id)}
              onchange={(e) => toggleFinding(f.id, e.currentTarget.checked)}
            />
            <span><span class="badge {f.severity}">{f.severity}</span> {f.repository}: {f.title}</span>
          </label>
        {/each}
        {#each missing as id (id)}
          <label class="check">
            <input type="checkbox" checked onchange={() => toggleFinding(id, false)} />
            <span class="error mono">{id} (no longer valid; uncheck to remove)</span>
          </label>
        {/each}
      </fieldset>
    {/if}
    {#if sessions.length > 0}
      <label>
        Written from session (optional)
        <select bind:value={draft.sourceSession}>
          <option value="">—</option>
          {#each sessions as s (s.id)}
            <option value={s.id}>
              {s.tool} in {s.anchor_repo}, {new Date(s.created_at).toLocaleString()}
            </option>
          {/each}
        </select>
      </label>
    {/if}
    <div class="row">
      <button class="primary" disabled={busy || !dirty} onclick={save}>Save handoff</button>
      {#if dirty}
        <button disabled={busy} onclick={() => (draft = JSON.parse(saved))}>Discard changes</button>
      {:else if current.handoff}
        <span class="muted">Saved {new Date(current.handoff.updated_at).toLocaleString()}</span>
      {/if}
    </div>
  </div>

  <div class="launch">
    <h3>Start a new session from this handoff</h3>
    {#if !tool?.supports_initial_prompt}
      <p class="muted">The selected tool ({options.tool || 'none'}) cannot receive a handoff.</p>
    {:else if !canLaunch}
      <p class="muted">Agents can only start while the task is ready and has no active run.</p>
    {:else}
      <p class="muted">
        Uses the tool, anchor and access chosen in the Agent card: {options.tool} in
        <strong>{options.anchor}</strong>, {options.scope === 'task' ? 'all task worktrees' : 'anchor only'}.
      </p>
      {#if task.members.length > 1}
        <label class="check">
          <input
            type="checkbox"
            bind:checked={describeRepositories}
            onchange={() => (preview = null)}
          />
          <span>
            Describe all task repositories (paths, branches) and that they work together
            {#if !tool?.supports_extra_dirs}
              <span class="muted">— {options.tool} is not granted them; it will ask before using them</span>
            {/if}
          </span>
        </label>
      {/if}
      <button disabled={busy || dirty} onclick={showPreview}>
        {dirty ? 'Save first to preview' : 'Preview first message…'}
      </button>
    {/if}

    {#if preview}
      <div class="preview">
        <p>
          <strong>{preview.tool}</strong> will start in <strong>{preview.anchor}</strong>
          ({preview.scope === 'task' ? 'all task worktrees' : 'anchor only'}) and receive exactly this
          first message:
        </p>
        <pre>{preview.text}</pre>
        <div class="row">
          <button class="primary" disabled={busy} onclick={confirmAndStart}>Confirm and start</button>
          <button disabled={busy} onclick={() => (preview = null)}>Cancel</button>
        </div>
      </div>
    {/if}
  </div>
</div>

<style>
  .form {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .cols {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 10px;
  }

  @media (max-width: 700px) {
    .cols {
      grid-template-columns: 1fr;
    }
  }

  fieldset {
    border: 1px solid var(--border);
    border-radius: 6px;
    padding: 8px 12px;
  }

  legend {
    color: var(--muted);
    font-size: 12.5px;
  }

  label.check {
    flex-direction: row;
    align-items: center;
    gap: 8px;
    color: var(--text);
    font-size: 14px;
    padding: 2px 0;
  }

  .launch {
    margin-top: 16px;
    border-top: 1px solid var(--border);
    padding-top: 12px;
  }

  h3 {
    font-size: 14px;
  }

  .preview {
    margin-top: 12px;
  }

  pre {
    background: var(--bg);
    border: 1px solid var(--border);
    border-radius: 6px;
    padding: 12px;
    white-space: pre-wrap;
    max-height: 360px;
    overflow: auto;
  }
</style>
