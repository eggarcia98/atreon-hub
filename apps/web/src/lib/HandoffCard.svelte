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
    type Room,
    type Tool,
  } from './api';
  import { go } from './router.svelte';

  let {
    room,
    current,
    findings,
    sessions,
    tools,
    tool,
    options,
    canLaunch,
    onchange,
  }: {
    room: Room;
    current: HandoffState;
    findings: Findings;
    sessions: Session[];
    tools: Tool[];
    tool: Tool | undefined;
    options: LaunchOptions;
    canLaunch: boolean;
    onchange: () => Promise<void>;
  } = $props();

  type Draft = {
    goal: string;
    nextSteps: string;
    /** A new log entry; empty when none is added. */
    progress: string;
    decisions: string;
    findingIds: string[];
    sourceSession: string;
  };

  function toDraft(s: HandoffState): Draft {
    const h = s.handoff;
    return {
      goal: h?.goal ?? '',
      progress: '',
      decisions: '',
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
    const decisions = lines(d.decisions);
    return {
      goal: d.goal,
      next_steps: lines(d.nextSteps),
      finding_ids: d.findingIds,
      source_session_id: d.sourceSession || null,
      source_run_id: null,
      update: d.progress.trim() || decisions.length ? { progress: d.progress, decisions } : null,
    };
  }

  // The saved state the draft started from; reset when the server's
  // handoff changes (after a save or reload).
  // An agent may save while the operator edits: the edit is kept and the
  // newer version is announced instead of replacing it.
  let draft = $state<Draft>(toDraft({ handoff: null, error: null }));
  let saved = $state('');
  let changedMeanwhile = $state(false);
  $effect(() => {
    const fresh = JSON.stringify(toDraft(current));
    if (fresh === saved) return;
    if (saved !== '' && JSON.stringify(draft) !== saved) {
      changedMeanwhile = true;
      return;
    }
    saved = fresh;
    draft = toDraft(current);
    changedMeanwhile = false;
  });
  const dirty = $derived(JSON.stringify(draft) !== saved);
  function takeLatest() {
    saved = JSON.stringify(toDraft(current));
    draft = toDraft(current);
    changedMeanwhile = false;
  }
  const who = (by: string | null | undefined) =>
    !by ? '' : by === 'operator' ? ' by you' : ` by ${by.replace(/^agent:?/, 'agent ').trim()}`;

  let error = $state('');
  let busy = $state(false);
  let preview = $state<HandoffPreview | null>(null);
  // Describe every room worktree (path, branch) and say they work together.
  let describeRepositories = $state(true);

  async function save() {
    busy = true;
    error = '';
    try {
      await api.saveHandoff(room.id, toEdit(draft));
      preview = null;
      saved = '';
      changedMeanwhile = false;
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

  // Where the handoff goes: a new session of the tool chosen in the Agent
  // card, or the latest session of any tool that can be resumed by its
  // exact ID (sessions are listed newest first).
  let target = $state<'new' | 'continue'>('new');
  const lastSession = $derived(
    sessions.find((s) => {
      const t = tools.find((x) => x.name === s.tool);
      return !!s.native_session_id && !!t?.available && t.supports_resume && t.supports_initial_prompt;
    }),
  );
  $effect(() => {
    if (!lastSession && target === 'continue') target = 'new';
  });
  const continuing = $derived(target === 'continue' && !!lastSession);

  function sessionLabel(s: Session): string {
    return `started ${new Date(s.created_at).toLocaleString()}, ${s.runs} run${s.runs === 1 ? '' : 's'}`;
  }

  async function showPreview() {
    busy = true;
    error = '';
    try {
      preview = await api.previewHandoff(room.id, {
        tool: continuing && lastSession ? lastSession.tool : options.tool,
        anchor: options.anchor,
        scope: options.scope,
        describe_repositories: room.members.length > 1 && describeRepositories,
        resume_session: continuing ? lastSession?.id : undefined,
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
      const handoff = { text: preview.text, describeRepositories: preview.describe_repositories };
      const session = sessions.find((s) => s.id === preview?.resume_session);
      const run = session
        ? await api.resume(room.id, session, options.agentInstructions, newIdempotencyKey(), handoff)
        : await api.launch(
            room.id,
            { ...options, tool: preview.tool, anchor: preview.anchor, scope: preview.scope },
            newIdempotencyKey(),
            handoff,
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
    Shared context of the room. Agents read it before they start and keep it up to date with
    <code>atreon handoff</code>; you can edit it here too. Progress and decisions form a log in time
    order: each save can add an entry, and earlier entries are never changed.
  </p>
  {#if current.error}
    <p class="error">
      {current.error}. Saving replaces the file with what is shown below.
    </p>
  {/if}
  {#if error}<p class="error">{error}</p>{/if}
  {#if changedMeanwhile && current.handoff}
    <p class="error">
      The handoff was saved{who(current.handoff.updated_by)} while you were editing. Saving now
      replaces the goal, next steps and findings with yours (the log is kept and your update is added).
      <button onclick={takeLatest}>Show the latest and drop my changes</button>
    </p>
  {/if}

  <div class="form">
    <label>
      Goal
      <textarea bind:value={draft.goal} rows="2"></textarea>
    </label>
    <label>
      Next steps (one per line)
      <textarea bind:value={draft.nextSteps} rows="3"></textarea>
    </label>
    <div class="log">
      <span class="legend">Updates (oldest first)</span>
      {#if !current.handoff?.updates.length}
        <p class="muted">No updates yet.</p>
      {:else}
        <ol>
          {#each current.handoff.updates as u, i (i)}
            <li>
              <span class="muted">{new Date(u.at).toLocaleString()} · {who(u.by).replace(/^ by /, '')}</span>
              {#if u.progress}<p>{u.progress}</p>{/if}
              {#if u.decisions?.length}
                <ul>
                  {#each u.decisions as d, j (j)}<li>{d}</li>{/each}
                </ul>
              {/if}
            </li>
          {/each}
        </ol>
      {/if}
    </div>
    <div class="cols">
      <label>
        Add an update: progress
        <textarea bind:value={draft.progress} rows="3"></textarea>
      </label>
      <label>
        Decisions of this update (one per line)
        <textarea bind:value={draft.decisions} rows="3"></textarea>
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
        <span class="muted">
          Saved {new Date(current.handoff.updated_at).toLocaleString()}{who(current.handoff.updated_by)}
        </span>
      {/if}
    </div>
  </div>

  <div class="launch">
    <h3>Start from this handoff</h3>
    {#if !canLaunch}
      <p class="muted">Agents can only start while the room is ready and has no active run.</p>
    {:else}
      <div class="targets">
        <label class="check">
          <input type="radio" value="new" bind:group={target} onchange={() => (preview = null)} />
          <span>New session <span class="muted">({options.tool || 'no tool'}, from the Agent card)</span></span>
        </label>
        {#if lastSession}
          <label class="check">
            <input
              type="radio"
              value="continue"
              bind:group={target}
              onchange={() => (preview = null)}
            />
            <span>
              Continue the last session:
              <strong>{lastSession.tool}</strong> in <strong>{lastSession.anchor_repo}</strong>
              <span class="muted">({sessionLabel(lastSession)})</span>
            </span>
          </label>
        {/if}
      </div>
      {#if continuing && lastSession}
        <p class="muted">The handoff becomes the next message of that conversation.</p>
      {:else if !tool?.supports_initial_prompt}
        <p class="muted">{options.tool || 'The selected tool'} cannot receive a handoff; choose an agent in the Agent card.</p>
      {:else}
        <p class="muted">
          Starts in <strong>{options.anchor}</strong>, {options.scope === 'room'
            ? 'all room worktrees'
            : 'anchor only'}, as chosen in the Agent card.
        </p>
      {/if}
      {#if room.members.length > 1}
        <label class="check">
          <input
            type="checkbox"
            bind:checked={describeRepositories}
            onchange={() => (preview = null)}
          />
          <span>
            Describe all room repositories (paths, branches) and that they work together
            {#if !tool?.supports_extra_dirs}
              <span class="muted">— {options.tool} is not granted them; it will ask before using them</span>
            {/if}
          </span>
        </label>
      {/if}
      <button
        disabled={busy || dirty || (!continuing && !tool?.supports_initial_prompt)}
        onclick={showPreview}
      >
        {dirty ? 'Save first to preview' : 'Preview first message…'}
      </button>
    {/if}

    {#if preview}
      <div class="preview">
        <p>
          <span class="badge {preview.resume_session ? 'warn' : 'ok'}"
            >{preview.resume_session ? 'Continues session' : 'New session'}</span
          >
          <strong>{preview.tool}</strong> in <strong>{preview.anchor}</strong>
          ({preview.scope === 'room' ? 'all room worktrees' : 'anchor only'}) will receive exactly this
          {preview.resume_session ? 'next' : 'first'} message:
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

  .log {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .log .legend {
    color: var(--ink-3);
    font-size: var(--fs-sm);
  }

  .log ol {
    list-style: none;
    margin: 0;
    padding: 0 0 0 10px;
    border-left: 2px solid var(--line);
    max-height: 320px;
    overflow: auto;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .log p {
    margin: 2px 0 0;
    white-space: pre-wrap;
  }

  .log ul {
    margin: 2px 0 0;
    padding-left: 18px;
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
    border: 1px solid var(--line);
    border-radius: var(--r-sm);
    padding: 8px 12px;
  }

  legend {
    color: var(--ink-3);
    font-size: var(--fs-sm);
  }

  label.check {
    flex-direction: row;
    align-items: center;
    gap: 8px;
    color: var(--ink);
    font-size: var(--fs-base);
    padding: 2px 0;
  }

  .targets {
    display: flex;
    flex-direction: column;
    gap: 4px;
    margin-bottom: 8px;
  }

  .launch {
    margin-top: 16px;
    border-top: 1px solid var(--line);
    padding-top: 12px;
  }

  h3 {
    font-size: var(--fs-base);
  }

  .preview {
    margin-top: 12px;
  }

  pre {
    background: var(--sunken);
    border: 1px solid var(--line);
    border-radius: var(--r-sm);
    padding: 12px;
    white-space: pre-wrap;
    max-height: 360px;
    overflow: auto;
  }
</style>
